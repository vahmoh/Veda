/*
 * SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
 * SPDX-License-Identifier: MIT
 *
 * The renderer's insides: devices, contexts and the objects of a context,
 * and what the command decoder (commands.c) uses of them.
 */

#ifndef VEDA_RENDERER_INTERNAL_H
#define VEDA_RENDERER_INTERNAL_H

#include <stdarg.h>
#include <stdbool.h>

#include "renderer.h"

#include "cso_cache/cso_context.h"
#include "pipe/p_context.h"
#include "pipe/p_screen.h"
#include "pipe/p_state.h"
#include "virgl_hw.h"
#include "virgl_protocol.h"

struct vr_device {
   struct pipe_screen *screen;
   char name[64];
   /* virgl's 24-bit depth formats with depth in the upper 24 bits of each
    * texel (as OpenGL's GL_UNSIGNED_INT_24_8 packs it), which OpenGL hosts
    * take, are kept with depth in the lower 24 bits: the driver has only
    * those (iris). See vr_format. */
   bool depth_low;
   /* How it takes memory from outside (vr_resource_import). */
   enum vr_import import;
   /* Whether what it does with memory from outside stays coherent with the
    * processors' caches as it is (VR_IMPORTS_SHARED): softpipe, which is a
    * processor, and i915 on GPUs that share the processor's last-level
    * cache (Gen12 up to Raptor Lake), which map memory from outside cached
    * there, so that it reads what processors wrote and they read what it
    * drew. Not where the GPU's caches are its own (xe, i915 on Meteor Lake
    * and later), whose mappings Gallium does not choose. */
   bool coherent;
   /* softpipe's: the memory of the display targets it let go of, which
    * nothing renders into or samples any more (vr_device_released). */
   void **released;
   unsigned num_released, released_cap;
   /* The GPU's device (its DRM descriptor) if its driver is i915, which
    * the renderer asks to map memory from outside as a display reads it
    * (vr_resource_import); -1 otherwise. */
   int i915_fd;
   /* What buffers are made for: a buffer may be bound anywhere later, and
    * a driver is told so, but virgl, whose host takes a buffer for one use
    * and lets it serve them all. */
   unsigned buffer_bind;
   /* Another machine renders (virgl's host), and keeps the images. */
   bool hosted;
};

/* A winsys_handle's type for memory given by its address (softpipe's
 * display targets, device.c). */
#define VR_HANDLE_MEMORY 0x7600

/* A shader, whose text may come in several commands. */
struct vr_shader {
   mesa_shader_stage stage;
   /* The driver's shader, once the text is complete. */
   void *cso;
   /* The text so far: `have` of `len` bytes. */
   char *text;
   uint32_t len, have;
   uint32_t num_tokens;
   struct pipe_stream_output_info so;
   /* What a draw with it must bring, as it declares (vr_shader_ok): a vertex
    * shader's vertex elements, and the vectors in each constant buffer. */
   unsigned inputs, constants[PIPE_MAX_CONSTANT_BUFFERS];
   /* The numbers of what a vertex shader passes on, or a fragment shader is
    * to be passed, a bit each. */
   uint32_t varyings;
   /* The vertex elements a vertex shader's inputs are to have, a bit each:
    * those the driver's compiler left in it, or all. */
   uint32_t elements;
};

struct vr_query {
   struct pipe_query *pq;
   unsigned type;
   /* Where its result goes: a resource with storage in the shared
    * memory, and the offset of a struct virgl_host_query_state in it. */
   uint32_t resource, offset;
   /* It counts; or it has ended since it last began, and has a result. */
   bool active, ended;
   /* While its result is yet to be written: its place among the context's
    * `pending`, from 1, and the sequence number of the fence it is written
    * after. (0: no result is waited for.) */
   uint32_t listed;
   uint64_t due;
};

/* An object of a context (`enum virgl_object_type`). */
struct vr_object {
   uint32_t type;
   /* What it counts for, once it has a handle. */
   struct vr_memory memory;
   union {
      struct pipe_blend_state blend;
      struct pipe_rasterizer_state rasterizer;
      struct pipe_depth_stencil_alpha_state dsa;
      struct pipe_sampler_state sampler;
      struct cso_velems_state elements;
      struct vr_shader shader;
      struct pipe_sampler_view *view;
      /* With a reference to its texture. */
      struct pipe_surface surface;
      struct vr_query query;
      struct pipe_stream_output_target *target;
   } u;
};

/* A resource: the driver's, or (staging, query results) only a range of
 * the shared memory. */
struct vr_resource {
   bool used;
   struct pipe_resource *pres;
   uint64_t backing_offset, backing_len;
   /* As created (virgl's numbers). */
   uint32_t target, format, bind;
   uint32_t width, height, depth, array_size, last_level, nr_samples;
   /* Its memory is from outside; and only sampled: nothing writes it (the
    * client may have no right to; vr_resource_import). */
   bool outside, readonly;
   /* What it counts for. */
   struct vr_memory memory;
};

/* Memory nothing holds, but the GPU may still be at work with (memory.c), in
 * bytes: that of resources, and what the driver wrote for the GPU to read. */
struct vr_loose {
   uint64_t size, copies;
};

struct vr_fence {
   /* Its number; the decoder's own (vr_fence_queue) have the one before's. */
   uint64_t seq;
   /* NULL (queued after the device failed): it signals with the one before
    * it. */
   struct pipe_fence_handle *handle;
   /* What is free once it has signaled, beyond what the one before frees. */
   struct vr_loose loose;
};


/* Object handles are looked up in chunks of this many. */
#define VR_CHUNK 1024u
/* Handles are below this. */
#define VR_MAX_HANDLES (1u << 20)
/* Resources a context may have at once. */
#define VR_MAX_RESOURCES (1u << 18)
/* Fences a context may have pending, each with a number of its own. */
#define VR_MAX_FENCES 1024u
/* The most bytes drivers are given to copy at once: each piece of an image
 * goes through memory of its own (vr_next_piece). */
#define VR_PIECE (1u << 20)
/* What a driver writes for the GPU to carry out a command, about. */
#define VR_COMMAND_MEMORY 256u

struct vr_context {
   struct vr_device *dev;
   struct pipe_context *pipe;
   struct cso_context *cso;
   uint8_t *shared;
   size_t shared_len;
   char error[256];
   /* Set when the device fails, or does not get done with the context's
    * work: everything since is lost. */
   bool lost;
   /* Its client is gone, and all it had (vr_context_close). */
   bool closed;

   struct vr_object **chunks[VR_MAX_HANDLES / VR_CHUNK];

   /* Resources by id (from 1); the ids free for reuse; and those of
    * resources that are destroyed but still bound, or a view's or a
    * surface's. */
   struct vr_resource *res;
   uint32_t res_cap, res_next;
   uint32_t *res_free, *res_held;
   unsigned num_res_free, num_res_held;

   /* What it takes, about, and the most it may (memory.c). In it: what is
    * kept for its objects, which take `objects` of that; its copies the GPU
    * may still be at work with; and what is loose, of which no fence frees
    * `loose` yet. */
   struct vr_memory used, most;
   struct vr_memory kept, objects;
   uint64_t copies;
   struct vr_loose loose;
   /* How long the GPU was waited for in this call, in nanoseconds. */
   uint64_t waited;

   /* What is bound, by handle (0: nothing). Sampler states are bound
    * through the cso context, which keeps copies. */
   uint32_t blend, dsa, rasterizer, elements, vs, fs;
   uint32_t views[MESA_SHADER_STAGES][PIPE_MAX_SHADER_SAMPLER_VIEWS];

   /* The framebuffer's attachments: color buffers (a bit each), those of
    * integers and those without alpha, and what the depth-stencil one has
    * (PIPE_CLEAR_DEPTH, PIPE_CLEAR_STENCIL). */
   uint32_t fb_colors, fb_integers, fb_opaque, fb_zs;
   /* How to blend depends on them: it is set at the draw, when they or the
    * blend state change. */
   bool blend_dirty;

   /* Vertex buffers: their resources (referenced), offsets and strides.
    * The strides belong to Gallium's vertex elements, and which elements
    * there are (`vertex_elements`, as they were set) to the vertex shader,
    * so the elements are set at the draw, when any of them changes. */
   struct pipe_vertex_buffer vbufs[PIPE_MAX_ATTRIBS];
   uint32_t strides[PIPE_MAX_ATTRIBS];
   unsigned num_vbufs;
   uint32_t vertex_elements;
   bool vertex_dirty;

   /* The index buffer (referenced). */
   struct pipe_resource *ib;
   unsigned ib_size, ib_offset;

   /* The user constants of each stage: the driver may keep using the
    * memory until they are replaced. */
   void *constants[MESA_SHADER_STAGES];
   /* The bytes bound to each constant buffer of each stage (the first is
    * the user constants). */
   uint32_t constant_bytes[MESA_SHADER_STAGES][PIPE_MAX_CONSTANT_BUFFERS];

   /* Stream output targets (referenced), set at the draw, which knows the
    * primitive. */
   struct pipe_stream_output_target *so[PIPE_MAX_SO_BUFFERS];
   unsigned num_so;
   uint32_t so_append;
   bool so_dirty;
   enum mesa_prim so_prim;

   /* Fences not yet known to have signaled, oldest first. */
   struct vr_fence *fences;
   unsigned num_fences, fences_cap;
   uint64_t last_seq, signaled;

   /* Handles of queries whose results are to be written, each once
    * (`vr_query.listed`). */
   uint32_t *pending;
   unsigned num_pending, pending_cap;
};

/* context.c */
bool vr_fail(struct vr_context *ctx, const char *fmt, ...);
/* The context is lost, for `why`: whatever it is asked from now on fails. */
bool vr_lose(struct vr_context *ctx, const char *why);
struct vr_object *vr_object(struct vr_context *ctx, uint32_t handle);
struct vr_object *vr_object_of(struct vr_context *ctx, uint32_t handle, uint32_t type);
bool vr_object_put(struct vr_context *ctx, uint32_t handle, struct vr_object *obj);
void vr_object_destroy(struct vr_context *ctx, uint32_t handle);
struct vr_resource *vr_resource(struct vr_context *ctx, uint32_t id);
uint8_t *vr_backing(struct vr_context *ctx, struct vr_resource *r, uint64_t offset, uint64_t len);
/* Lets go of the destroyed resources that nothing holds any more. */
void vr_resources_sweep(struct vr_context *ctx);
bool vr_query_wait_later(struct vr_context *ctx, uint32_t handle);
void vr_query_forget_result(struct vr_context *ctx, struct vr_query *q);
/* Writes a query's result, if it is in; or, once the GPU is `done` with the
 * query, what stands for one that never will be. */
bool vr_query_write(struct vr_context *ctx, struct vr_query *q, bool done);
/* The next piece of `box`, a part of a level of `t`, after `piece` (the first
 * after an empty one): of `most` bytes, or one row of blocks if that is more.
 * False after the last. */
bool vr_next_piece(const struct pipe_resource *t, const struct pipe_box *box, unsigned most, struct pipe_box *piece);
/* Queues a fence without a number of its own: what is loose is free once it
 * has signaled. */
void vr_fence_queue(struct vr_context *ctx);
/* Forgets the fences that have signaled, with what follows from it: query
 * results written, memory free. */
void vr_fences_retire(struct vr_context *ctx);
/* Waits for the oldest pending fence. False if there is none, or it does not
 * signal in time: then the context is lost. */
bool vr_fence_wait_oldest(struct vr_context *ctx, uint64_t timeout_ns);

/* memory.c */
void vr_memory_init(struct vr_context *ctx);
/* What an object, a shader of `text` bytes and a resource like `t` take. */
struct vr_memory vr_object_memory(void);
struct vr_memory vr_shader_memory(const struct vr_device *dev, uint32_t text);
struct vr_memory vr_resource_memory(const struct vr_device *dev, const struct pipe_resource *t);
/* Counts `size` for a new resource, if the context may have it, and has what
 * its next objects need besides. */
bool vr_memory_take(struct vr_context *ctx, struct vr_memory size);
/* `size`, counted for a resource, is free: the GPU never had it. */
void vr_memory_give(struct vr_context *ctx, struct vr_memory size);
/* Nothing holds a resource that counted for `size` any more: it is loose. */
void vr_memory_let_go(struct vr_context *ctx, struct vr_memory size);
/* Counts `size` for a new object, and no more for one that is gone. */
bool vr_memory_take_object(struct vr_context *ctx, struct vr_memory size);
void vr_memory_give_object(struct vr_context *ctx, struct vr_memory size);
/* Counts `size` bytes (VR_PIECE at most) that the driver is about to write
 * for the GPU to read, once there is room for them. False if the context is
 * lost: the GPU does not get done with those before. */
bool vr_memory_copy(struct vr_context *ctx, uint64_t size);
/* A fence has signaled: `loose` is free. */
void vr_memory_pass(struct vr_context *ctx, struct vr_loose loose);
/* The client asked for something that may have made memory loose: much of it
 * gets a fence, and so is free soon, whatever the client does next. */
void vr_memory_tidy(struct vr_context *ctx);
/* The context has let go of all it had: it counts for what is loose. */
void vr_memory_close(struct vr_context *ctx);

/* shaders.c */
/* Whether the shader `s` is `tokens` of may go to the driver: its stage and
 * what it captures are set. Notes in `s` what its draws must bring. */
bool vr_shader_ok(const struct vr_device *dev, const struct tgsi_token *tokens, struct vr_shader *s);

/* conventions.c */
/* Fragment shader `tokens` (in virgl's conventions) in the driver's, as
 * `out` (NULL when they are the same, or for another stage's shader);
 * false if it cannot be. The caller frees `out` (tgsi_free_tokens). */
bool vr_adapt_fragment_inputs(const struct tgsi_token *tokens, struct pipe_screen *screen, struct tgsi_token **out);

/* formats.c */
enum pipe_format vr_format_from_virgl(uint32_t format);
enum pipe_format vr_format(const struct vr_device *dev, uint32_t format);
bool vr_format_rotated(const struct vr_device *dev, uint32_t format);
/* Whether images of a format serve for `bind` (PIPE_BIND_*). */
bool vr_image_supported(const struct vr_device *dev, enum pipe_format format, enum pipe_texture_target target,
                        unsigned samples, unsigned bind);
/* Whether vertices may have a format: whether the driver fetches it. What a
 * driver does not (virgl: GL_FIXED's), a cso context would translate, in
 * this process and without looking where a draw's vertices end. The library
 * does so instead, in the program's. */
bool vr_vertex_supported(const struct vr_device *dev, enum pipe_format format);
void vr_rotate_depth(uint8_t *mem, unsigned layers, uint64_t rows, uint64_t row, uint64_t stride,
                     uint64_t layer_stride, bool to_low);

#endif
