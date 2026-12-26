/*
 * SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
 * SPDX-License-Identifier: MIT
 *
 * The memory contexts take: counted, and bounded. Nothing below refuses what
 * there is no memory for: iris makes any number of images, and ends the
 * program, for every client of the renderer, once Linux has no pages for
 * those a batch uses.
 *
 * A resource counts from when it is made until nothing holds it any more:
 * one that its client destroyed may still be bound, or be a view's. From
 * then on it is loose: nobody's, but the GPU may still be at work with it.
 * So is what a driver writes for the GPU to read: what it copies through
 * into an image, constants, the commands themselves. What is loose counts
 * until a fence queued after it has signaled (`vr_fence.loose`).
 *
 * A context that is refused an image can go on without it; one whose next
 * object or copy is refused has lost everything. So some memory is set
 * aside for either in each context, and counts from its beginning, needed
 * or not: what other contexts take never leaves it without. Only for its
 * objects and copies does a context wait for the GPU, and only for work of
 * its own.
 */

#include "internal.h"

#include "util/format/u_format.h"
#include "util/os_time.h"
#include "util/u_inlines.h"
#include "util/u_math.h"

/* What a driver keeps for a context, and for an object or a resource
 * besides its contents, about. */
#define CONTEXT_MEMORY (2ull << 20)
#define OBJECT_MEMORY 2048ull
/* A shader as a driver keeps it, once compiled: so many times its text. */
#define SHADER_GROWTH 8ull
/* Set aside for the objects a context makes after an image. */
#define OBJECTS_KEPT (2ull << 20)
/* Set aside for its copies: the largest there is. */
#define COPIES_KEPT ((uint64_t)VR_PIECE)
/* The most it may copy through at once where there is the memory. In
 * quarters, each with a fence of its own, so that a context that goes on
 * copying waits only for copies the GPU has mostly long done. */
#define COPIES_MOST (32ull << 20)
#define FENCE_AT (COPIES_MOST / 4)
/* How long a context's work is waited for in one call before the context is
 * lost: the window system waits 2 seconds for the renderer. */
#define WAIT_NS 1000000000ull

/* A size as drivers take it: in pages, and from a MiB up in twos of them. */
static uint64_t
in_pieces(uint64_t size)
{
   return size < (1u << 20) ? align64(size, 4096) : align64(size, 2u << 20);
}

struct vr_memory
vr_object_memory(void)
{
   return (struct vr_memory){.here = OBJECT_MEMORY};
}

struct vr_memory
vr_shader_memory(const struct vr_device *dev, uint32_t text)
{
   uint64_t size = SHADER_GROWTH * text;
   return dev->hosted ? (struct vr_memory){.here = OBJECT_MEMORY, .host = size}
                      : (struct vr_memory){.here = OBJECT_MEMORY + size};
}

struct vr_memory
vr_resource_memory(const struct vr_device *dev, const struct pipe_resource *t)
{
   if (t->target == PIPE_BUFFER) {
      uint64_t size = in_pieces(t->width0);
      return (struct vr_memory){.here = OBJECT_MEMORY + size, .host = dev->hosted ? size : 0};
   }
   uint64_t size = 0;
   for (unsigned level = 0; level <= t->last_level; level++)
      size += (uint64_t)util_format_get_stride(t->format, u_minify(t->width0, level)) *
              util_format_get_nblocksy(t->format, u_minify(t->height0, level)) * util_num_layers(t, level);
   size *= MAX2(t->nr_samples, 1);
   /* An eighth for what GPUs keep beside an image (which of its parts are
    * compressed or clear). */
   size = in_pieces(size + size / 8);
   return dev->hosted ? (struct vr_memory){.here = OBJECT_MEMORY + in_pieces(1), .host = size}
                      : (struct vr_memory){.here = OBJECT_MEMORY + size};
}

/* ---- What a context takes ----------------------------------------------- */

static struct vr_memory
sum(struct vr_memory a, struct vr_memory b)
{
   return (struct vr_memory){a.here + b.here, a.host + b.host};
}

/* What `a` has beyond `b`, of either memory. */
static struct vr_memory
beyond(struct vr_memory a, struct vr_memory b)
{
   return (struct vr_memory){a.here > b.here ? a.here - b.here : 0, a.host > b.host ? a.host - b.host : 0};
}

/* What is kept for objects at most: beyond what they take, what is set
 * aside for more. */
static struct vr_memory
kept_at_most(const struct vr_context *ctx)
{
   return sum(ctx->objects, (struct vr_memory){OBJECTS_KEPT, OBJECTS_KEPT});
}

/* What copies of so many bytes count for. */
static uint64_t
counted(const struct vr_context *ctx, uint64_t copies)
{
   return ctx->closed ? copies : MAX2(copies, COPIES_KEPT);
}

static bool
fits(const struct vr_context *ctx, struct vr_memory size)
{
   return size.here <= ctx->most.here && ctx->used.here <= ctx->most.here - size.here &&
          size.host <= ctx->most.host && ctx->used.host <= ctx->most.host - size.host;
}

static bool
refuse(struct vr_context *ctx, struct vr_memory size)
{
   return vr_fail(ctx, "%llu KiB of memory more than the %llu KiB it has",
                  (unsigned long long)(size.here + size.host) / 1024,
                  (unsigned long long)(ctx->used.here + ctx->used.host) / 1024);
}

static bool
is_loose(const struct vr_context *ctx)
{
   return ctx->loose.size || ctx->loose.copies;
}

/* Waits until the GPU is done with some of what is loose; false if nothing
 * is, or the GPU does not get done in time. */
static bool
wait_for_some(struct vr_context *ctx)
{
   if (is_loose(ctx))
      vr_fence_queue(ctx);
   int64_t since = os_time_get_nano();
   bool done = vr_fence_wait_oldest(ctx, WAIT_NS - ctx->waited);
   ctx->waited = MIN2(ctx->waited + (uint64_t)(os_time_get_nano() - since), WAIT_NS);
   return done;
}

bool
vr_memory_take(struct vr_context *ctx, struct vr_memory size)
{
   struct vr_memory more = beyond(kept_at_most(ctx), ctx->kept);
   if (!fits(ctx, sum(size, more))) {
      vr_resources_sweep(ctx);
      if (is_loose(ctx))
         vr_fence_queue(ctx);
      vr_fences_retire(ctx);
      if (!fits(ctx, sum(size, more)))
         return refuse(ctx, size);
   }
   ctx->kept = sum(ctx->kept, more);
   ctx->used = sum(ctx->used, sum(size, more));
   return true;
}

void
vr_memory_give(struct vr_context *ctx, struct vr_memory size)
{
   ctx->used = beyond(ctx->used, size);
}

void
vr_memory_let_go(struct vr_context *ctx, struct vr_memory size)
{
   ctx->used.host -= size.host;
   ctx->loose.size += size.here;
}

bool
vr_memory_take_object(struct vr_context *ctx, struct vr_memory size)
{
   struct vr_memory more = beyond(sum(ctx->objects, size), ctx->kept);
   if (!fits(ctx, more))
      vr_resources_sweep(ctx);
   while (!fits(ctx, more)) {
      if (!wait_for_some(ctx))
         return refuse(ctx, size);
   }
   ctx->objects = sum(ctx->objects, size);
   ctx->kept = sum(ctx->kept, more);
   ctx->used = sum(ctx->used, more);
   return true;
}

void
vr_memory_give_object(struct vr_context *ctx, struct vr_memory size)
{
   ctx->objects = beyond(ctx->objects, size);
   struct vr_memory over = beyond(ctx->kept, kept_at_most(ctx));
   ctx->kept = beyond(ctx->kept, over);
   ctx->used = beyond(ctx->used, over);
}

/* What copies of `size` bytes more count for. */
static struct vr_memory
copies_more(const struct vr_context *ctx, uint64_t size)
{
   return (struct vr_memory){.here = counted(ctx, ctx->copies + size) - counted(ctx, ctx->copies)};
}

static bool
may_copy(const struct vr_context *ctx, uint64_t size)
{
   uint64_t copies = ctx->copies + size;
   return copies <= COPIES_KEPT || (copies <= COPIES_MOST && fits(ctx, copies_more(ctx, size)));
}

bool
vr_memory_copy(struct vr_context *ctx, uint64_t size)
{
   /* Before this copy is counted: the fence does not stand for it. */
   if (ctx->loose.copies && ctx->loose.copies + size > FENCE_AT)
      vr_fence_queue(ctx);
   while (!may_copy(ctx, size)) {
      if (!wait_for_some(ctx))
         return vr_fail(ctx, "the GPU does not get done with %llu KiB of copies",
                        (unsigned long long)ctx->copies / 1024);
   }
   ctx->used = sum(ctx->used, copies_more(ctx, size));
   ctx->copies += size;
   ctx->loose.copies += size;
   return true;
}

void
vr_memory_pass(struct vr_context *ctx, struct vr_loose loose)
{
   ctx->used.here -= loose.size + counted(ctx, ctx->copies) - counted(ctx, ctx->copies - loose.copies);
   ctx->copies -= loose.copies;
}

void
vr_memory_tidy(struct vr_context *ctx)
{
   vr_resources_sweep(ctx);
   if (ctx->loose.size + ctx->loose.copies > FENCE_AT)
      vr_fence_queue(ctx);
}

/* ---- Contexts ----------------------------------------------------------- */

VR_API struct vr_memory
vr_context_least(void)
{
   return (struct vr_memory){CONTEXT_MEMORY + OBJECTS_KEPT + COPIES_KEPT, OBJECTS_KEPT};
}

void
vr_memory_init(struct vr_context *ctx)
{
   ctx->used = vr_context_least();
   ctx->kept = kept_at_most(ctx);
   ctx->most = (struct vr_memory){UINT64_MAX, UINT64_MAX};
}

void
vr_memory_close(struct vr_context *ctx)
{
   ctx->used = beyond(ctx->used, ctx->kept);
   ctx->used.here -= counted(ctx, ctx->copies) - ctx->copies;
   ctx->kept = (struct vr_memory){0};
   ctx->closed = true;
   /* What the driver has for the context itself may be at work too. */
   ctx->loose.size += CONTEXT_MEMORY;
}

VR_API struct vr_memory
vr_context_memory(struct vr_context *ctx)
{
   vr_fences_retire(ctx);
   return ctx->used;
}

VR_API void
vr_context_set_memory(struct vr_context *ctx, struct vr_memory most)
{
   ctx->most = most;
}
