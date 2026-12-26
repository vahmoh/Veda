/*
 * SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
 * SPDX-License-Identifier: MIT
 *
 * Contexts: their objects and resources, fences, and the query results
 * written into the memory shared with the client.
 */

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "internal.h"

#ifdef VR_IRIS
#include <xf86drm.h>

#include "drm-uapi/i915_drm.h"
#endif

#include "frontend/winsys_handle.h"
#include "util/format/u_format.h"
#include "util/os_time.h"
#include "util/u_atomic.h"
#include "util/u_inlines.h"
#include "util/u_math.h"
#include "util/u_surface.h"

bool
vr_fail(struct vr_context *ctx, const char *fmt, ...)
{
   /* What fails on a lost context fails for that. */
   if (ctx->lost)
      return false;
   va_list ap;
   va_start(ap, fmt);
   vsnprintf(ctx->error, sizeof(ctx->error), fmt, ap);
   va_end(ap);
   return false;
}

bool
vr_lose(struct vr_context *ctx, const char *why)
{
   vr_fail(ctx, "%s", why);
   ctx->lost = true;
   return false;
}

VR_API const char *
vr_context_error(const struct vr_context *ctx)
{
   return ctx->error;
}

/* ---- Objects ------------------------------------------------------------ */

struct vr_object *
vr_object(struct vr_context *ctx, uint32_t handle)
{
   if (handle == 0 || handle >= VR_MAX_HANDLES)
      return NULL;
   struct vr_object **chunk = ctx->chunks[handle / VR_CHUNK];
   return chunk ? chunk[handle % VR_CHUNK] : NULL;
}

struct vr_object *
vr_object_of(struct vr_context *ctx, uint32_t handle, uint32_t type)
{
   struct vr_object *o = vr_object(ctx, handle);
   return o && o->type == type ? o : NULL;
}

/* Unbinds a view: a driver holds on to those it has bound, and their images
 * would take their memory until others are in their place. */
static void
unbind_view(struct vr_context *ctx, uint32_t handle)
{
   struct pipe_sampler_view *none = NULL;
   for (unsigned st = 0; st <= MESA_SHADER_FRAGMENT; st++) {
      for (unsigned i = 0; i < PIPE_MAX_SHADER_SAMPLER_VIEWS; i++) {
         if (ctx->views[st][i] != handle)
            continue;
         ctx->pipe->set_sampler_views(ctx->pipe, st, i, 1, 0, &none);
         ctx->views[st][i] = 0;
      }
   }
}

/* Frees an object, unbinding it first wherever it is bound. */
static void
object_free(struct vr_context *ctx, uint32_t handle, struct vr_object *o)
{
   struct pipe_context *pipe = ctx->pipe;
   vr_memory_give_object(ctx, o->memory);
   switch (o->type) {
   case VIRGL_OBJECT_BLEND:
      if (ctx->blend == handle)
         ctx->blend = 0;
      break;
   case VIRGL_OBJECT_DSA:
      if (ctx->dsa == handle)
         ctx->dsa = 0;
      break;
   case VIRGL_OBJECT_RASTERIZER:
      if (ctx->rasterizer == handle)
         ctx->rasterizer = 0;
      break;
   case VIRGL_OBJECT_VERTEX_ELEMENTS:
      if (ctx->elements == handle) {
         ctx->elements = 0;
         ctx->vertex_dirty = true;
      }
      break;
   case VIRGL_OBJECT_SHADER: {
      struct vr_shader *s = &o->u.shader;
      if (s->cso) {
         if (s->stage == MESA_SHADER_VERTEX) {
            if (ctx->vs == handle) {
               cso_set_vertex_shader_handle(ctx->cso, NULL);
               ctx->vs = 0;
            }
            pipe->delete_vs_state(pipe, s->cso);
         } else {
            if (ctx->fs == handle) {
               cso_set_fragment_shader_handle(ctx->cso, NULL);
               ctx->fs = 0;
            }
            pipe->delete_fs_state(pipe, s->cso);
         }
      }
      free(s->text);
      break;
   }
   case VIRGL_OBJECT_SAMPLER_STATE:
      /* Bound ones stay bound: the cso context has copies. */
      break;
   case VIRGL_OBJECT_SAMPLER_VIEW:
      if (handle)
         unbind_view(ctx, handle);
      pipe_sampler_view_release(o->u.view);
      break;
   case VIRGL_OBJECT_SURFACE:
      pipe_resource_reference(&o->u.surface.texture, NULL);
      break;
   case VIRGL_OBJECT_QUERY:
      vr_query_forget_result(ctx, &o->u.query);
      if (o->u.query.active)
         pipe->end_query(pipe, o->u.query.pq);
      pipe->destroy_query(pipe, o->u.query.pq);
      break;
   case VIRGL_OBJECT_STREAMOUT_TARGET:
      pipe_so_target_reference(&o->u.target, NULL);
      break;
   }
   free(o);
}

bool
vr_object_put(struct vr_context *ctx, uint32_t handle, struct vr_object *obj)
{
   if (handle == 0 || handle >= VR_MAX_HANDLES) {
      object_free(ctx, 0, obj);
      return vr_fail(ctx, "object handle %u is out of range", handle);
   }
   struct vr_memory memory =
      obj->type == VIRGL_OBJECT_SHADER ? vr_shader_memory(ctx->dev, obj->u.shader.len) : vr_object_memory();
   if (!vr_memory_take_object(ctx, memory)) {
      object_free(ctx, 0, obj);
      return false;
   }
   obj->memory = memory;
   struct vr_object ***chunk = &ctx->chunks[handle / VR_CHUNK];
   if (!*chunk) {
      *chunk = calloc(VR_CHUNK, sizeof(**chunk));
      if (!*chunk) {
         object_free(ctx, 0, obj);
         return vr_fail(ctx, "out of memory");
      }
   }
   /* A handle in use names the new object from now on. */
   struct vr_object *old = (*chunk)[handle % VR_CHUNK];
   if (old)
      object_free(ctx, handle, old);
   (*chunk)[handle % VR_CHUNK] = obj;
   return true;
}

void
vr_object_destroy(struct vr_context *ctx, uint32_t handle)
{
   struct vr_object *o = vr_object(ctx, handle);
   if (!o)
      return;
   ctx->chunks[handle / VR_CHUNK][handle % VR_CHUNK] = NULL;
   object_free(ctx, handle, o);
}

/* ---- Resources ---------------------------------------------------------- */

struct vr_resource *
vr_resource(struct vr_context *ctx, uint32_t id)
{
   if (id == 0 || id >= ctx->res_next || !ctx->res[id].used)
      return NULL;
   return &ctx->res[id];
}

uint8_t *
vr_backing(struct vr_context *ctx, struct vr_resource *r, uint64_t offset, uint64_t len)
{
   if (!r || offset > r->backing_len || len > r->backing_len - offset)
      return NULL;
   return ctx->shared + r->backing_offset + offset;
}

static unsigned
pipe_bind(uint32_t virgl)
{
   unsigned bind = 0;
   if (virgl & VIRGL_BIND_DEPTH_STENCIL)
      bind |= PIPE_BIND_DEPTH_STENCIL;
   if (virgl & VIRGL_BIND_RENDER_TARGET)
      bind |= PIPE_BIND_RENDER_TARGET;
   if (virgl & VIRGL_BIND_SAMPLER_VIEW)
      bind |= PIPE_BIND_SAMPLER_VIEW;
   return bind;
}

/* Whether the driver can make the resource `t` describes, as far as its
 * limits go. */
static bool
check_texture(struct vr_context *ctx, const struct pipe_resource *t)
{
   struct pipe_screen *s = ctx->dev->screen;
   const struct pipe_caps *c = &s->caps;
   unsigned max = c->max_texture_2d_size;
   unsigned layers = 1;
   switch (t->target) {
   case PIPE_TEXTURE_2D:
      break;
   case PIPE_TEXTURE_3D:
      max = 1u << (MAX2(c->max_texture_3d_levels, 1) - 1);
      break;
   case PIPE_TEXTURE_CUBE:
      max = 1u << (MAX2(c->max_texture_cube_levels, 1) - 1);
      layers = 6;
      if (t->width0 != t->height0)
         return vr_fail(ctx, "a cube map %ux%u", t->width0, t->height0);
      break;
   case PIPE_TEXTURE_2D_ARRAY:
      layers = t->array_size;
      if (layers > c->max_texture_array_layers)
         return vr_fail(ctx, "%u layers", layers);
      break;
   default:
      return vr_fail(ctx, "texture target %u", t->target);
   }
   if (t->target != PIPE_TEXTURE_2D_ARRAY && t->array_size != layers)
      return vr_fail(ctx, "%u layers for target %u", t->array_size, t->target);
   if (t->target != PIPE_TEXTURE_3D && t->depth0 != 1)
      return vr_fail(ctx, "depth %u for target %u", t->depth0, t->target);
   if (!t->width0 || !t->height0 || !t->depth0 || !t->array_size ||
       t->width0 > max || t->height0 > max || t->depth0 > max)
      return vr_fail(ctx, "a %ux%ux%u texture", t->width0, t->height0, t->depth0);
   unsigned biggest = MAX3(t->width0, t->height0, t->target == PIPE_TEXTURE_3D ? t->depth0 : 1);
   if (t->last_level > util_logbase2(biggest))
      return vr_fail(ctx, "%u levels of a %u texture", t->last_level + 1, biggest);
   /* virgl's host counts them by width and height alone, and one more. It
    * stops the whole context where what it did not make is used. */
   if (ctx->dev->hosted && t->last_level > util_logbase2(MAX2(t->width0, t->height0)) + 1)
      return vr_fail(ctx, "%u levels of a %ux%ux%u texture, on virgl's host", t->last_level + 1, t->width0,
                     t->height0, t->depth0);
   if (t->nr_samples > 1 && (t->target != PIPE_TEXTURE_2D || t->last_level))
      return vr_fail(ctx, "%u samples for target %u", t->nr_samples, t->target);
   if (!vr_image_supported(ctx->dev, t->format, t->target, t->nr_samples, t->bind))
      return vr_fail(ctx, "format %s with %u samples and binding 0x%x", util_format_name(t->format),
                     t->nr_samples, t->bind);
   return true;
}

/* Lets go of a destroyed resource: its id is free. */
static void
release(struct vr_context *ctx, uint32_t id)
{
   struct vr_resource *r = &ctx->res[id];
   pipe_resource_reference(&r->pres, NULL);
   vr_memory_let_go(ctx, r->memory);
   ctx->res_free[ctx->num_res_free++] = id;
}

/* Whether anything but the table holds the resource. */
static bool
is_held(const struct vr_resource *r)
{
   return r->pres && p_atomic_read(&r->pres->reference.count) > 1;
}

void
vr_resources_sweep(struct vr_context *ctx)
{
   for (unsigned i = 0; i < ctx->num_res_held;) {
      uint32_t id = ctx->res_held[i];
      if (is_held(&ctx->res[id])) {
         i++;
         continue;
      }
      ctx->res_held[i] = ctx->res_held[--ctx->num_res_held];
      release(ctx, id);
   }
}

/* A new resource id (0 if there are too many). */
static uint32_t
new_resource_id(struct vr_context *ctx)
{
   if (ctx->num_res_free)
      return ctx->res_free[--ctx->num_res_free];
   if (ctx->res_next == 0)
      ctx->res_next = 1;
   if (ctx->res_next >= VR_MAX_RESOURCES)
      return 0;
   if (ctx->res_next >= ctx->res_cap) {
      uint32_t cap = MAX2(ctx->res_cap * 2, 256);
      struct vr_resource *res = realloc(ctx->res, cap * sizeof(*res));
      uint32_t *free_ids = realloc(ctx->res_free, cap * sizeof(*free_ids));
      uint32_t *held = realloc(ctx->res_held, cap * sizeof(*held));
      if (res)
         ctx->res = res;
      if (free_ids)
         ctx->res_free = free_ids;
      if (held)
         ctx->res_held = held;
      if (!res || !free_ids || !held)
         return 0;
      memset(ctx->res + ctx->res_cap, 0, (cap - ctx->res_cap) * sizeof(*res));
      ctx->res_cap = cap;
   }
   return ctx->res_next++;
}

/* Gives `pres` (the reference), counted as `memory`, an id, as virgl's `a`
 * describes it. */
static int
add_resource(struct vr_context *ctx, struct pipe_resource *pres, struct vr_memory memory,
             const struct vr_resource_args *a, uint64_t backing_offset, uint64_t backing_len, uint32_t *id)
{
   uint32_t n = new_resource_id(ctx);
   if (!n) {
      pipe_resource_reference(&pres, NULL);
      vr_memory_let_go(ctx, memory);
      vr_fail(ctx, "too many resources");
      return VR_NO_MEMORY;
   }
   struct vr_resource *r = &ctx->res[n];
   memset(r, 0, sizeof(*r));
   r->used = true;
   r->pres = pres;
   r->memory = memory;
   r->backing_offset = backing_offset;
   r->backing_len = backing_len;
   r->target = a->target;
   r->format = a->format;
   r->bind = a->bind;
   r->width = a->width;
   r->height = a->height;
   r->depth = a->depth;
   r->array_size = a->array_size;
   r->last_level = a->last_level;
   r->nr_samples = a->nr_samples;
   *id = n;
   return VR_OK;
}

bool
vr_next_piece(const struct pipe_resource *t, const struct pipe_box *box, unsigned most, struct pipe_box *piece)
{
   if (t->target == PIPE_BUFFER) {
      int x = piece->width ? piece->x + piece->width : box->x;
      *piece = *box;
      piece->x = x;
      piece->width = MIN2(box->x + box->width - x, (int)most);
      return piece->width > 0;
   }
   unsigned row = util_format_get_stride(t->format, box->width);
   uint64_t image = (uint64_t)row * util_format_get_nblocksy(t->format, box->height);
   int y = box->y, z = box->z;
   if (piece->depth) {
      /* Below the one before, or behind it. */
      y = piece->y + piece->height;
      z = piece->z;
      if (y == box->y + box->height) {
         y = box->y;
         z += piece->depth;
      }
   }
   int height = MAX2(most / row, 1) * util_format_get_blockheight(t->format);
   /* One image at a time, as Mesa's OpenGL moves them, of a cube map's faces
    * (virgl's host takes no more in one transfer) and of depth or stencil
    * (a driver that keeps the two apart, as iris does, has memory for one
    * image where it puts them together, whatever the box). */
   bool one = t->target == PIPE_TEXTURE_CUBE || util_format_is_depth_or_stencil(t->format);
   int depth = one ? 1 : (int)MAX2(most / image, 1);
   *piece = *box;
   piece->y = y;
   piece->z = z;
   piece->height = MIN2(box->y + box->height - y, height);
   piece->depth = MIN2(box->z + box->depth - z, depth);
   return piece->depth > 0;
}

/* Zeros enough for any texel or block (16 bytes at most), and for a
 * buffer's bytes a piece at a time. */
static const uint8_t zeros[64 * 1024];

/* Writes zeros over every byte of level `level` of `pres` through
 * mappings: for what no clear reaches (a compressed image on a driver that
 * clears texel by texel). */
static bool
zero_by_mapping(struct vr_context *ctx, struct pipe_resource *pres, unsigned level)
{
   struct pipe_context *pipe = ctx->pipe;
   unsigned height = pres->target == PIPE_TEXTURE_1D || pres->target == PIPE_TEXTURE_1D_ARRAY
                        ? 1
                        : u_minify(pres->height0, level);
   struct pipe_box all, box = {0};
   u_box_3d(0, 0, 0, u_minify(pres->width0, level), height, util_num_layers(pres, level), &all);
   while (vr_next_piece(pres, &all, VR_PIECE, &box)) {
      unsigned rows = util_format_get_nblocksy(pres->format, box.height);
      unsigned row_bytes = util_format_get_stride(pres->format, box.width);
      if (!vr_memory_copy(ctx, (uint64_t)row_bytes * rows * box.depth))
         return false;
      struct pipe_transfer *t = NULL;
      uint8_t *map = pipe->texture_map(pipe, pres, level, PIPE_MAP_WRITE | PIPE_MAP_DISCARD_RANGE, &box, &t);
      if (!map)
         return false;
      for (int z = 0; z < box.depth; z++) {
         for (unsigned y = 0; y < rows; y++)
            memset(map + z * t->layer_stride + y * t->stride, 0, row_bytes);
      }
      pipe->texture_unmap(pipe, t);
   }
   return true;
}

/* Clears the multisampled image `pres`, which maps nowhere, to zero (depth
 * 0): a color image by the driver's clear of a texture where it has one,
 * which takes the image as it is (iris's clear of a render target takes
 * its surface for one of iris's own, which a template is not, and would
 * clear in a format of the template's bytes); a depth buffer as such. */
static bool
zero_multisampled(struct pipe_context *pipe, struct pipe_resource *pres)
{
   unsigned layers = util_num_layers(pres, 0);
   if (!util_format_is_depth_or_stencil(pres->format) && pipe->clear_texture) {
      struct pipe_box box;
      u_box_3d(0, 0, 0, pres->width0, pres->height0, layers, &box);
      pipe->clear_texture(pipe, pres, 0, &box, zeros);
      return true;
   }
   struct pipe_surface s;
   u_surface_default_template(&s, pres);
   s.first_layer = 0;
   s.last_layer = layers - 1;
   s.level = 0;
   if (util_format_is_depth_or_stencil(pres->format)) {
      if (!pipe->clear_depth_stencil)
         return false;
      const struct util_format_description *d = util_format_description(pres->format);
      unsigned planes = (util_format_has_depth(d) ? PIPE_CLEAR_DEPTH : 0) |
                        (util_format_has_stencil(d) ? PIPE_CLEAR_STENCIL : 0);
      pipe->clear_depth_stencil(pipe, &s, planes, 0.0, 0, 0, 0, pres->width0, pres->height0, false);
      return true;
   }
   if (!pipe->clear_render_target)
      return false;
   union pipe_color_union black;
   memset(&black, 0, sizeof(black));
   pipe->clear_render_target(pipe, &s, &black, 0, 0, pres->width0, pres->height0, false);
   return true;
}

/* Has every byte of the new resource `pres` read as zero, whatever its
 * memory held: drivers recycle memory other contexts freed (Mesa's caches
 * of buffers keep it within the process, which serves every client), and
 * a client must not see what another drew. False if it cannot be done. */
static bool
zero_resource(struct vr_context *ctx, struct pipe_resource *pres)
{
   struct pipe_context *pipe = ctx->pipe;
   if (pres->target == PIPE_BUFFER) {
      unsigned size = pres->width0;
      /* A clear on the device where the driver has one, of whole words. */
      unsigned cleared = pipe->clear_buffer ? size & ~3u : 0;
      if (cleared) {
         uint32_t zero = 0;
         pipe->clear_buffer(pipe, pres, 0, cleared, &zero, sizeof(zero));
      }
      for (unsigned at = cleared; at < size; at += sizeof(zeros)) {
         unsigned piece = MIN2(size - at, sizeof(zeros));
         if (!vr_memory_copy(ctx, piece))
            return false;
         pipe->buffer_subdata(pipe, pres, PIPE_MAP_WRITE, at, piece, zeros);
      }
      return true;
   }
   if (pres->nr_samples > 1)
      return zero_multisampled(pipe, pres);
   for (unsigned level = 0; level <= pres->last_level; level++) {
      if (pipe->clear_texture && !util_format_is_compressed(pres->format)) {
         unsigned height = pres->target == PIPE_TEXTURE_1D || pres->target == PIPE_TEXTURE_1D_ARRAY
                              ? 1
                              : u_minify(pres->height0, level);
         struct pipe_box box;
         u_box_3d(0, 0, 0, u_minify(pres->width0, level), height, util_num_layers(pres, level), &box);
         pipe->clear_texture(pipe, pres, level, &box, zeros);
      } else if (!zero_by_mapping(ctx, pres, level)) {
         return false;
      }
   }
   return true;
}

VR_API int
vr_resource_create(struct vr_context *ctx, const struct vr_resource_args *a, uint64_t backing_offset,
                   uint64_t backing_len, uint32_t *id)
{
   *id = 0;
   ctx->waited = 0;
   if (backing_offset > ctx->shared_len || backing_len > ctx->shared_len - backing_offset) {
      vr_fail(ctx, "storage at %llu, %llu bytes, outside the shared memory", (unsigned long long)backing_offset,
              (unsigned long long)backing_len);
      return VR_INVALID;
   }
   struct pipe_resource *pres = NULL;
   struct vr_memory memory = vr_object_memory();
   if (a->bind & (VIRGL_BIND_STAGING | VIRGL_BIND_CUSTOM)) {
      /* Memory only: staging, or where query results go. */
      if (a->target != PIPE_BUFFER || !backing_len) {
         vr_fail(ctx, "a staging resource without storage");
         return VR_INVALID;
      }
      if (!vr_memory_take(ctx, memory))
         return VR_NO_MEMORY;
   } else {
      struct pipe_resource t = {0};
      t.target = a->target;
      t.usage = PIPE_USAGE_DEFAULT;
      if (a->target == PIPE_BUFFER) {
         if (!a->width) {
            vr_fail(ctx, "an empty buffer");
            return VR_INVALID;
         }
         /* A buffer may be bound anywhere later, whatever it was made for
          * (see vr_device). */
         t.format = PIPE_FORMAT_R8_UNORM;
         t.bind = ctx->dev->buffer_bind;
         t.width0 = a->width;
         t.height0 = t.depth0 = t.array_size = 1;
      } else {
         t.format = vr_format(ctx->dev, a->format);
         if (t.format == PIPE_FORMAT_NONE) {
            vr_fail(ctx, "format %u", a->format);
            return VR_INVALID;
         }
         if (a->height > 0xFFFF || a->depth > 0xFFFF || a->array_size > 0xFFFF || a->last_level > 15 ||
             a->nr_samples > 16) {
            vr_fail(ctx, "a %ux%ux%u texture of %u layers", a->width, a->height, a->depth, a->array_size);
            return VR_INVALID;
         }
         t.bind = pipe_bind(a->bind);
         t.width0 = a->width;
         t.height0 = a->height;
         t.depth0 = a->depth;
         t.array_size = a->array_size;
         t.last_level = a->last_level;
         t.nr_samples = t.nr_storage_samples = a->nr_samples > 1 ? a->nr_samples : 0;
         if (!check_texture(ctx, &t))
            return VR_INVALID;
      }
      memory = vr_resource_memory(ctx->dev, &t);
      if (!vr_memory_take(ctx, memory))
         return VR_NO_MEMORY;
      pres = ctx->dev->screen->resource_create(ctx->dev->screen, &t);
      if (!pres) {
         vr_memory_give(ctx, memory);
         vr_fail(ctx, "the driver could not make a resource");
         return VR_NO_MEMORY;
      }
      if (!zero_resource(ctx, pres)) {
         pipe_resource_reference(&pres, NULL);
         vr_memory_let_go(ctx, memory);
         vr_fail(ctx, "a new resource could not be cleared");
         return VR_NO_MEMORY;
      }
   }
   return add_resource(ctx, pres, memory, a, backing_offset, backing_len, id);
}

#ifdef VR_IRIS
/* Makes what the GPU draws into `pres`, memory from outside (a picture a
 * display shows), reach that memory, where the display reads it. i915 maps
 * memory imported from outside as it maps its own by default: on Gen12
 * (Tiger Lake to Raptor Lake) through its PAT's first entry, cached in the
 * processor's last-level cache, which a display engine does not read, so
 * that the display would show what was in memory before the GPU drew, in
 * stale lines of 16 pixels. i915 makes its own pictures uncached as a
 * display plane takes them; these go to the display through an import of
 * their own (the display driver's), so the renderer's is made so here,
 * before the GPU draws into it. False where it cannot be: i915 on Meteor
 * Lake and later, whose mappings are chosen as they are made, and xe,
 * whose iris chooses them from what Gallium does not say. */
static bool
display_coherent(struct vr_device *dev, struct pipe_screen *s, struct pipe_resource *pres)
{
   if (dev->i915_fd < 0)
      return false;
   struct winsys_handle h;
   memset(&h, 0, sizeof(h));
   h.type = WINSYS_HANDLE_TYPE_KMS;
   if (!s->resource_get_handle(s, NULL, pres, &h, PIPE_HANDLE_USAGE_FRAMEBUFFER_WRITE))
      return false;
   struct drm_i915_gem_caching caching = {.handle = h.handle, .caching = I915_CACHING_DISPLAY};
   return drmIoctl(dev->i915_fd, DRM_IOCTL_I915_GEM_SET_CACHING, &caching) == 0;
}
#endif

VR_API int
vr_resource_import(struct vr_context *ctx, const struct vr_resource_args *a, int fd, void *memory, uint32_t stride,
                   uint32_t *id)
{
   *id = 0;
   struct pipe_screen *s = ctx->dev->screen;
   enum pipe_format format = vr_format(ctx->dev, a->format);
   if (a->target != PIPE_TEXTURE_2D || a->depth != 1 || a->array_size != 1 || a->last_level || a->nr_samples > 1 ||
       !a->width || !a->height || a->width > 16384 || a->height > 16384) {
      vr_fail(ctx, "memory from outside as a %ux%u texture of target %u", a->width, a->height, a->target);
      return VR_INVALID;
   }
   if (format == PIPE_FORMAT_NONE || util_format_get_blocksize(format) != 4 || stride / 4 < a->width) {
      vr_fail(ctx, "memory from outside in format %u, rows %u bytes apart", a->format, stride);
      return VR_INVALID;
   }
   /* Drawn into, sampled (a copy's source too), or both; shown by a
    * display, which needs what is drawn into it. */
   const uint32_t uses = VIRGL_BIND_RENDER_TARGET | VIRGL_BIND_SAMPLER_VIEW;
   bool scanout = a->bind & VIRGL_BIND_SCANOUT, drawn = a->bind & VIRGL_BIND_RENDER_TARGET;
   if (!(a->bind & uses) || a->bind & ~(uses | VIRGL_BIND_SCANOUT) || (scanout && !drawn)) {
      vr_fail(ctx, "memory from outside bound as 0x%x", a->bind);
      return VR_INVALID;
   }
   /* Processors read it too: only where what the device does with it stays
    * coherent with their caches. */
   if (!scanout && !ctx->dev->coherent) {
      vr_fail(ctx, "%s does not keep memory from outside coherent with the processors' caches", ctx->dev->name);
      return VR_INVALID;
   }
   struct pipe_resource t = {0};
   t.target = PIPE_TEXTURE_2D;
   t.format = format;
   t.width0 = a->width;
   t.height0 = a->height;
   t.depth0 = t.array_size = 1;
   t.usage = PIPE_USAGE_DEFAULT;
   t.bind = pipe_bind(a->bind & uses);
   if (!vr_image_supported(ctx->dev, format, PIPE_TEXTURE_2D, 0, t.bind)) {
      vr_fail(ctx, "format %s cannot be %s", util_format_name(format), drawn ? "drawn into" : "sampled");
      return VR_INVALID;
   }
   t.bind |= PIPE_BIND_SHARED | (scanout ? PIPE_BIND_SCANOUT : 0);
   struct winsys_handle h;
   memset(&h, 0, sizeof(h));
   h.stride = stride;
   h.format = format;
   /* DRM_FORMAT_MOD_LINEAR: rows one after the other, as displays scan
    * them out. */
   h.modifier = 0;
   switch (ctx->dev->import) {
#ifdef VR_IRIS
   case VR_IMPORT_FD:
      if (fd < 0)
         return VR_INVALID;
      h.type = WINSYS_HANDLE_TYPE_FD;
      h.handle = fd;
      break;
#endif
   case VR_IMPORT_MEMORY:
      if (!memory)
         return VR_INVALID;
      h.type = VR_HANDLE_MEMORY;
      h.com_obj = memory;
      break;
   default:
      vr_fail(ctx, "the device takes no memory from outside");
      return VR_INVALID;
   }
   struct vr_memory record = vr_object_memory();
   if (!vr_memory_take(ctx, record))
      return VR_NO_MEMORY;
   struct pipe_resource *pres = s->resource_from_handle(s, &t, &h, drawn ? PIPE_HANDLE_USAGE_FRAMEBUFFER_WRITE : 0);
   if (!pres) {
      vr_memory_give(ctx, record);
      vr_fail(ctx, "the driver could not take the memory");
      return VR_NO_MEMORY;
   }
#ifdef VR_IRIS
   /* A display would not see what the GPU draws: the client draws on the
    * processor instead. (A picture processors read keeps i915's mapping,
    * which is coherent with them: `coherent`.) */
   if (ctx->dev->import == VR_IMPORT_FD && scanout && !display_coherent(ctx->dev, s, pres)) {
      pipe_resource_reference(&pres, NULL);
      vr_memory_give(ctx, record);
      vr_fail(ctx, "what %s draws into memory from outside would not reach a display", ctx->dev->name);
      return VR_INVALID;
   }
#endif
   int e = add_resource(ctx, pres, record, a, 0, 0, id);
   if (e == VR_OK) {
      struct vr_resource *r = vr_resource(ctx, *id);
      r->outside = true;
      r->readonly = !drawn;
   }
   return e;
}

static void
resource_destroy(struct vr_context *ctx, uint32_t id)
{
   struct vr_resource *r = vr_resource(ctx, id);
   if (!r)
      return;
   r->used = false;
   /* Whatever still uses it (bound state, views, surfaces) has a reference
    * of its own, and its memory counts for that long. Not memory from
    * outside, which is to be the client's again as soon as it can. */
   if (is_held(r) && !r->outside)
      ctx->res_held[ctx->num_res_held++] = id;
   else
      release(ctx, id);
}

VR_API void
vr_resource_destroy(struct vr_context *ctx, uint32_t id)
{
   resource_destroy(ctx, id);
   vr_memory_tidy(ctx);
}

/* ---- Queries ------------------------------------------------------------ */

static bool
is_predicate(unsigned type)
{
   return type == PIPE_QUERY_OCCLUSION_PREDICATE || type == PIPE_QUERY_OCCLUSION_PREDICATE_CONSERVATIVE ||
          type == PIPE_QUERY_SO_OVERFLOW_PREDICATE || type == PIPE_QUERY_SO_OVERFLOW_ANY_PREDICATE ||
          type == PIPE_QUERY_GPU_FINISHED;
}

/* How long a driver may take to have a query's result once the GPU is done
 * with the query: some of virgl's hosts have it a moment later. */
#define RESULT_NS 100000000ll

/* Asks the driver for a query's result: false if it has none, which, if the
 * GPU is `done` with the query, it never will, and the context is lost. The
 * driver is not asked to wait for one. iris and virgl would for ever for one
 * that does not come, as after the GPU was reset before it got to the
 * query's end, and every client of the renderer with them. */
static bool
query_result(struct vr_context *ctx, struct vr_query *q, bool done, union pipe_query_result *result)
{
   int64_t since = os_time_get_nano();
   while (!ctx->pipe->get_query_result(ctx->pipe, q->pq, false, result)) {
      if (!done || ctx->lost)
         return false;
      if (os_time_get_nano() - since > RESULT_NS)
         return vr_lose(ctx, "the GPU was done with a query and left no result");
      os_time_sleep(50);
   }
   return true;
}

bool
vr_query_write(struct vr_context *ctx, struct vr_query *q, bool done)
{
   union pipe_query_result result;
   memset(&result, 0, sizeof(result));
   if (!query_result(ctx, q, done, &result)) {
      if (!done)
         return false;
      /* The device failed: say that samples passed, the safe answer. */
      memset(&result, 0, sizeof(result));
      result.u64 = 1;
      result.b = true;
   }
   uint64_t value = is_predicate(q->type) ? result.b : result.u64;
   uint8_t *at = vr_backing(ctx, vr_resource(ctx, q->resource), q->offset, sizeof(struct virgl_host_query_state));
   vr_query_forget_result(ctx, q);
   /* Where the client has no place for it, it goes nowhere: nor where the
    * state could not be stored at once (Arm processors fault). */
   if (!at || (uintptr_t)at % _Alignof(struct virgl_host_query_state))
      return true;
   struct virgl_host_query_state *st = (struct virgl_host_query_state *)at;
   memcpy(&st->result, &value, sizeof(value));
   st->result_size = sizeof(value);
   /* The client may read it at any time: the result before the state. */
   __atomic_store_n(&st->query_state, VIRGL_QUERY_STATE_DONE, __ATOMIC_RELEASE);
   return true;
}

bool
vr_query_wait_later(struct vr_context *ctx, uint32_t handle)
{
   struct vr_object *o = vr_object_of(ctx, handle, VIRGL_OBJECT_QUERY);
   if (!o)
      return false;
   o->u.query.due = ctx->last_seq + 1;
   if (o->u.query.listed)
      return true;
   if (ctx->num_pending == ctx->pending_cap) {
      unsigned cap = MAX2(ctx->pending_cap * 2, 16);
      uint32_t *p = realloc(ctx->pending, cap * sizeof(*p));
      if (!p)
         return vr_fail(ctx, "out of memory");
      ctx->pending = p;
      ctx->pending_cap = cap;
   }
   ctx->pending[ctx->num_pending++] = handle;
   o->u.query.listed = ctx->num_pending;
   return true;
}

/* A query's result is not waited for any more, if it was: the last of the
 * pending ones takes its place. */
void
vr_query_forget_result(struct vr_context *ctx, struct vr_query *q)
{
   if (!q->listed)
      return;
   uint32_t last = ctx->pending[--ctx->num_pending];
   ctx->pending[q->listed - 1] = last;
   if (q->listed - 1 != ctx->num_pending)
      vr_object(ctx, last)->u.query.listed = q->listed;
   q->listed = 0;
}

/* Writes the results that the fences signaled so far make due. */
static void
write_due_results(struct vr_context *ctx)
{
   for (unsigned i = 0; i < ctx->num_pending;) {
      struct vr_query *q = &vr_object(ctx, ctx->pending[i])->u.query;
      /* Written, it leaves the list, and another comes to its place. */
      if (q->due <= ctx->signaled)
         vr_query_write(ctx, q, true);
      else
         i++;
   }
}

/* ---- Fences ------------------------------------------------------------- */

/* Pending fences there is room for from the beginning. */
#define FIRST_FENCES 16u

/* Queues a fence after everything so far, with the number `seq`: a new one,
 * or the last there was. */
static void
queue_fence(struct vr_context *ctx, uint64_t seq)
{
   struct pipe_screen *s = ctx->dev->screen;
   struct pipe_fence_handle *handle = NULL;
   if (!ctx->lost)
      ctx->pipe->flush(ctx->pipe, &handle, 0);
   if (ctx->num_fences == ctx->fences_cap && ctx->fences_cap < VR_MAX_FENCES) {
      struct vr_fence *more = realloc(ctx->fences, ctx->fences_cap * 2 * sizeof(*more));
      if (more) {
         ctx->fences = more;
         ctx->fences_cap *= 2;
      }
   }
   struct vr_fence *f;
   if (ctx->num_fences < ctx->fences_cap) {
      f = &ctx->fences[ctx->num_fences++];
      *f = (struct vr_fence){.handle = handle};
   } else {
      /* The newest pending one stands for both: it signals once this has. */
      f = &ctx->fences[ctx->num_fences - 1];
      if (handle) {
         s->fence_reference(s, &f->handle, NULL);
         f->handle = handle;
      }
   }
   f->seq = seq;
   f->loose.size += ctx->loose.size;
   f->loose.copies += ctx->loose.copies;
   ctx->loose = (struct vr_loose){0};
}

VR_API int
vr_fence(struct vr_context *ctx, uint64_t *seq)
{
   vr_resources_sweep(ctx);
   *seq = ++ctx->last_seq;
   queue_fence(ctx, *seq);
   return ctx->lost ? VR_LOST : VR_OK;
}

void
vr_fence_queue(struct vr_context *ctx)
{
   queue_fence(ctx, ctx->last_seq);
}

void
vr_fences_retire(struct vr_context *ctx)
{
   struct pipe_screen *s = ctx->dev->screen;
   unsigned n = 0;
   while (n < ctx->num_fences) {
      struct vr_fence *f = &ctx->fences[n];
      if (f->handle && !s->fence_finish(s, ctx->pipe, f->handle, 0))
         break;
      s->fence_reference(s, &f->handle, NULL);
      ctx->signaled = f->seq;
      vr_memory_pass(ctx, f->loose);
      n++;
   }
   if (n) {
      ctx->num_fences -= n;
      memmove(ctx->fences, ctx->fences + n, ctx->num_fences * sizeof(*ctx->fences));
      write_due_results(ctx);
   }
}

bool
vr_fence_wait_oldest(struct vr_context *ctx, uint64_t timeout_ns)
{
   struct pipe_screen *s = ctx->dev->screen;
   if (!ctx->num_fences)
      return false;
   struct pipe_fence_handle *handle = ctx->fences[0].handle;
   if (handle && !s->fence_finish(s, ctx->pipe, handle, timeout_ns))
      return vr_lose(ctx, "the GPU does not get done");
   vr_fences_retire(ctx);
   return true;
}

VR_API uint64_t
vr_fence_signaled(struct vr_context *ctx)
{
   vr_fences_retire(ctx);
   return ctx->signaled;
}

/* What signals when the pending fence numbered `seq` does: its handle, or,
 * if it has none (it was queued after the device failed), that of the one
 * before it; NULL if there is none before it either. */
static struct pipe_fence_handle *
handle_of(const struct vr_context *ctx, uint64_t seq)
{
   unsigned i = 0;
   while (ctx->fences[i].seq < seq)
      i++;
   while (i > 0 && !ctx->fences[i].handle)
      i--;
   return ctx->fences[i].handle;
}

VR_API int
vr_fence_fd(struct vr_context *ctx, uint64_t *seq)
{
   struct pipe_screen *s = ctx->dev->screen;
   /* The decoder's own before it have the number of one that signaled. */
   unsigned i = 0;
   while (i < ctx->num_fences && ctx->fences[i].seq <= ctx->signaled)
      i++;
   if (i == ctx->num_fences || !s->caps.native_fence_fd || !s->fence_get_fd)
      return -1;
   *seq = ctx->fences[i].seq;
   struct pipe_fence_handle *handle = handle_of(ctx, *seq);
   return handle ? s->fence_get_fd(s, handle) : -1;
}

VR_API int
vr_fence_wait(struct vr_context *ctx, uint64_t seq, uint64_t timeout_ns)
{
   if (seq > ctx->last_seq) {
      vr_fail(ctx, "fence %llu was never queued", (unsigned long long)seq);
      return VR_INVALID;
   }
   vr_fences_retire(ctx);
   if (seq <= ctx->signaled)
      return VR_OK;
   struct pipe_screen *s = ctx->dev->screen;
   struct pipe_fence_handle *handle = handle_of(ctx, seq);
   if (handle && !s->fence_finish(s, ctx->pipe, handle, timeout_ns))
      return VR_TIMEOUT;
   vr_fences_retire(ctx);
   return VR_OK;
}

/* ---- Contexts ----------------------------------------------------------- */

/* Frees what a context has of its own memory. */
static void
context_free(struct vr_context *ctx)
{
   for (unsigned i = 0; i < ARRAY_SIZE(ctx->constants); i++)
      free(ctx->constants[i]);
   free(ctx->res);
   free(ctx->res_free);
   free(ctx->res_held);
   free(ctx->fences);
   free(ctx->pending);
   free(ctx);
}

/* The GPU was reset, and Linux runs no more of the context's work: what it
 * drew then had no end, or the GPU failed with it. iris would go on without
 * what is missing now, and a program that draws the same again would stop
 * the GPU, and the screen, again and again. */
static void
device_reset(void *data, enum pipe_reset_status status)
{
   vr_lose(data, status == PIPE_GUILTY_CONTEXT_RESET ? "the GPU was reset with this context's work"
                                                     : "the GPU was reset");
}

VR_API struct vr_context *
vr_context_create(struct vr_device *dev, uint8_t *shared, size_t len)
{
   struct vr_context *ctx = calloc(1, sizeof(*ctx));
   if (!ctx)
      return NULL;
   ctx->dev = dev;
   ctx->shared = shared;
   ctx->shared_len = len;
   vr_memory_init(ctx);
   ctx->fences_cap = FIRST_FENCES;
   ctx->fences = calloc(ctx->fences_cap, sizeof(*ctx->fences));
   if (ctx->fences)
      ctx->pipe = dev->screen->context_create(dev->screen, NULL, 0);
   if (!ctx->pipe) {
      context_free(ctx);
      return NULL;
   }
   /* Vertices only ever come from buffers, of 32-bit components at most:
    * the cso context translates only what the driver cannot fetch. */
   ctx->cso = cso_create_context(ctx->pipe, CSO_NO_USER_VERTEX_BUFFERS | CSO_NO_64B_VERTEX_BUFFERS);
   if (!ctx->cso) {
      ctx->pipe->destroy(ctx->pipe);
      context_free(ctx);
      return NULL;
   }
   if (ctx->pipe->set_device_reset_callback) {
      struct pipe_device_reset_callback cb = {.reset = device_reset, .data = ctx};
      ctx->pipe->set_device_reset_callback(ctx->pipe, &cb);
   }
   return ctx;
}

/* Unbinds what the decoder binds on the driver itself (the cso context
 * unbinds its own when it goes): drivers are not all ready to be destroyed
 * with views bound (softpipe frees their textures' caches first, and then
 * the views' textures through them). */
static void
unbind(struct vr_context *ctx)
{
   struct pipe_screen *s = ctx->dev->screen;
   struct pipe_sampler_view *none[PIPE_MAX_SHADER_SAMPLER_VIEWS] = {NULL};
   for (unsigned st = 0; st <= MESA_SHADER_FRAGMENT; st++) {
      unsigned views = MIN2(s->shader_caps[st].max_sampler_views, PIPE_MAX_SHADER_SAMPLER_VIEWS);
      if (views)
         ctx->pipe->set_sampler_views(ctx->pipe, st, 0, views, 0, none);
      unsigned buffers = MIN2(s->shader_caps[st].max_const_buffers, PIPE_MAX_CONSTANT_BUFFERS);
      for (unsigned i = 0; i < buffers; i++)
         ctx->pipe->set_constant_buffer(ctx->pipe, st, i, NULL);
   }
}

VR_API uint64_t
vr_context_close(struct vr_context *ctx)
{
   if (ctx->closed)
      return ctx->last_seq;
   unbind(ctx);
   for (unsigned c = 0; c < ARRAY_SIZE(ctx->chunks); c++) {
      if (!ctx->chunks[c])
         continue;
      for (unsigned i = 0; i < VR_CHUNK; i++) {
         if (ctx->chunks[c][i])
            vr_object_destroy(ctx, c * VR_CHUNK + i);
      }
      free(ctx->chunks[c]);
      ctx->chunks[c] = NULL;
   }
   cso_destroy_context(ctx->cso);
   for (unsigned i = 0; i < ARRAY_SIZE(ctx->vbufs); i++)
      pipe_vertex_buffer_unreference(&ctx->vbufs[i]);
   pipe_resource_reference(&ctx->ib, NULL);
   for (unsigned i = 0; i < ARRAY_SIZE(ctx->so); i++)
      pipe_so_target_reference(&ctx->so[i], NULL);
   for (uint32_t id = 1; id < ctx->res_next; id++) {
      if (ctx->res[id].used)
         resource_destroy(ctx, id);
   }
   while (ctx->num_res_held)
      release(ctx, ctx->res_held[--ctx->num_res_held]);
   vr_memory_close(ctx);
   queue_fence(ctx, ++ctx->last_seq);
   return ctx->last_seq;
}

VR_API void
vr_context_destroy(struct vr_context *ctx)
{
   if (!ctx)
      return;
   vr_context_close(ctx);
   struct pipe_screen *s = ctx->dev->screen;
   for (unsigned i = 0; i < ctx->num_fences; i++)
      s->fence_reference(s, &ctx->fences[i].handle, NULL);
   ctx->pipe->destroy(ctx->pipe);
   context_free(ctx);
}
