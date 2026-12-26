/*
 * SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
 * SPDX-License-Identifier: MIT
 *
 * Veda's renderer: carries out the virgl command streams of Veda's OpenGL
 * ES library (`gl`) on a Gallium driver, in the driver VM (as virglrenderer
 * carries them out on a host's OpenGL; `gl` speaks the same protocol to
 * both).
 *
 * A device is a Gallium screen: the driver of the GPU (iris, or virgl on
 * QEMU's virtio-gpu), or softpipe (for tests). A context is one client's: its objects, its resources and its
 * fences, and the memory it shares with the renderer (its staging area and
 * query results). Everything a client sends is checked before it reaches
 * the driver: a client can fail its own context, never the renderer.
 */

#ifndef VEDA_RENDERER_H
#define VEDA_RENDERER_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#if defined(_WIN32) && defined(VR_EXPORTS)
#define VR_API __declspec(dllexport)
#elif defined(VR_EXPORTS)
#define VR_API __attribute__((visibility("default")))
#else
#define VR_API
#endif

#ifdef __cplusplus
extern "C" {
#endif

struct vr_device;
struct vr_context;

/* A resource as virgl creates it (virgl_renderer_resource_create_args,
 * without the handle). */
struct vr_resource_args {
   uint32_t target, format, bind, width, height, depth;
   uint32_t array_size, last_level, nr_samples, flags;
};

enum vr_result {
   VR_OK = 0,
   /* A malformed or impossible request: the client is at fault. */
   VR_INVALID = -1,
   VR_NO_MEMORY = -2,
   /* The device failed. */
   VR_LOST = -3,
   /* A wait ran out of time. */
   VR_TIMEOUT = -4,
};

/* A device on Gallium's software rasterizer. */
VR_API struct vr_device *vr_device_create_softpipe(void);
/* A device on an Intel GPU (iris), through the DRM device `fd`. */
VR_API struct vr_device *vr_device_create_iris(int fd);
/* A device on the GPU of the DRM device `fd`, through the Gallium driver
 * for its Linux driver: iris for i915's and xe's, virgl for virtio-gpu's.
 * NULL if none was built for it. */
VR_API struct vr_device *vr_device_create_drm(int fd);
/* A device on virgl over virglrenderer's test server on this machine
 * (vtest, at VTEST_SOCKET_NAME or /tmp/.virgl_test): the GPU as the driver
 * VM's renderer has it under QEMU, for the host's tests. */
VR_API struct vr_device *vr_device_create_vtest(void);
VR_API void vr_device_destroy(struct vr_device *dev);
/* Whether each context is to have a device of its own, through a file of its
 * own of the DRM device (vr_device_create_drm), to be apart from the others:
 * once OpenGL on virgl's host has refused a command, the host carries out no
 * more for the file that sent it, whichever of its contexts it was. */
VR_API bool vr_device_for_one(struct vr_device *dev);
/* The renderer's name, for the client ("softpipe", "Intel ..."). */
VR_API const char *vr_device_name(struct vr_device *dev);
/* Fills `out` with the device's capability set 2 (struct virgl_caps_v2);
 * returns its size, or 0 if `len` is too small for it. */
VR_API size_t vr_device_caps(struct vr_device *dev, void *out, size_t len);

/* A context. Its resources may be backed by ranges of `shared` (`len`
 * bytes the client also has mapped). */
VR_API struct vr_context *vr_context_create(struct vr_device *dev, uint8_t *shared, size_t len);
/* Lets go of all the context has: its client is gone. Returns the number of
 * a last fence, after which the GPU is done with all of its work and it
 * takes no memory any more. Until then its fences and its memory may be
 * asked for, and nothing else. */
VR_API uint64_t vr_context_close(struct vr_context *ctx);
/* Destroys a context, closed or not. */
VR_API void vr_context_destroy(struct vr_context *ctx);
/* Why the context's last call failed, for the log. */
VR_API const char *vr_context_error(const struct vr_context *ctx);

/* Memory, in bytes: this machine's, where GPUs that share the processor's
 * have theirs, and that of the machine that renders for it (virgl's host),
 * which keeps the images there. */
struct vr_memory {
   uint64_t here, host;
};

/* What a context takes, about: its resources while anything holds them, its
 * shaders and other objects, and what the GPU may still be at work with:
 * resources it let go of, and what its driver wrote for the GPU to read.
 * Memory from outside does not count. */
VR_API struct vr_memory vr_context_memory(struct vr_context *ctx);
/* What each takes from its beginning: some is set aside for its objects and
 * copies, so that these have room when others have taken the rest. */
VR_API struct vr_memory vr_context_least(void);
/* The most it may take from now on (any, unless set). A resource that would
 * take it beyond that is refused, and may have room once a later fence has
 * signaled; for an object or a copy it waits for the GPU to be done with its
 * own work. */
VR_API void vr_context_set_memory(struct vr_context *ctx, struct vr_memory most);

/* Creates a resource, if the context may have the memory
 * (vr_context_set_memory); `backing_len` bytes of the shared memory from
 * `backing_offset` back it (0: none). Its handle goes to `*id`. Every byte
 * of a resource the driver makes reads as zero, whatever its memory held
 * before (another context's, freed). */
VR_API int vr_resource_create(struct vr_context *ctx, const struct vr_resource_args *args,
                              uint64_t backing_offset, uint64_t backing_len, uint32_t *id);
VR_API void vr_resource_destroy(struct vr_context *ctx, uint32_t id);

/* How a device takes memory from outside to render into or sample
 * (vr_resource_import): none, a dma-buf's file descriptor (a GPU's), or
 * the memory's address in this process (softpipe). */
enum vr_import {
   VR_IMPORT_NONE = 0,
   VR_IMPORT_FD = 1,
   VR_IMPORT_MEMORY = 2,
};
VR_API enum vr_import vr_device_import(struct vr_device *dev);

/* What memory from outside a device takes (vr_resource_import), as bits: a
 * display's pictures, which it renders into for a display to show (it may
 * still refuse one, where what it draws would not reach the display), and
 * pictures that processors read and write too, which it renders into or
 * samples coherently with their caches (i915 where the GPU shares the
 * processor's last-level cache, and softpipe). */
#define VR_IMPORTS_DISPLAY (1u << 0)
#define VR_IMPORTS_SHARED (1u << 1)
VR_API unsigned vr_device_imports(struct vr_device *dev);

/* Creates a 2D resource (`args`: one level, single sampled, a format of
 * 32-bit pixels) whose storage is memory from outside, rows `stride` bytes
 * apart, which the device renders into (`args->bind` has
 * VIRGL_BIND_RENDER_TARGET) or samples (VIRGL_BIND_SAMPLER_VIEW), or both,
 * in place: a display's picture (VIRGL_BIND_SCANOUT, with
 * VIRGL_BIND_RENDER_TARGET; VR_IMPORTS_DISPLAY), or a picture processors
 * read and write too (VR_IMPORTS_SHARED). One that is only sampled is
 * never written: nothing draws into it, copies to it or writes it (its
 * memory may be the client's to read only, and mapped so). It is the
 * dma-buf `fd` (VR_IMPORT_FD: the device takes what it needs of it, and
 * the caller closes it) or `memory` (VR_IMPORT_MEMORY: mapped by the
 * caller until the device lets go of it, vr_device_released, or the context
 * is gone). Once a fence after the drawing has signaled, the memory holds
 * what was drawn. Its handle goes to `*id`. */
VR_API int vr_resource_import(struct vr_context *ctx, const struct vr_resource_args *args, int fd, void *memory,
                              uint32_t stride, uint32_t *id);
/* The memory from outside (VR_IMPORT_MEMORY) the device let go of since the
 * last call: the resources made of it are gone, and nothing renders into
 * or samples it any more, so that it may be unmapped. Up to `max`
 * addresses go to `out`; returns how many. */
VR_API size_t vr_device_released(struct vr_device *dev, void **out, size_t max);

/* Carries out `count` words of commands. When it returns, what transfers
 * read from the shared memory has been read and what they write there has
 * been written (the GPU may still be working on the rest). */
VR_API int vr_submit(struct vr_context *ctx, const uint32_t *words, size_t count);

/* Queues a fence after everything submitted so far; its number goes to
 * `*seq` (fences signal in order). With very many pending, the one before it
 * signals no sooner than it does. */
VR_API int vr_fence(struct vr_context *ctx, uint64_t *seq);
/* The number of the last fence that has signaled. Writes the results of
 * the queries that were due by then into the shared memory first. */
VR_API uint64_t vr_fence_signaled(struct vr_context *ctx);
/* A file descriptor that becomes readable once the oldest fence that
 * vr_fence_signaled left pending has signaled (the next to: fences signal
 * in order), and that fence's number in `*seq`: a sync_file of the GPU's
 * driver, for the caller to wait for the fence among its other files
 * rather than ask vr_fence_signaled again and again. The caller closes
 * it. -1 if no fence is pending, or the device gives no such files
 * (softpipe, whose fences have signaled once vr_fence returns; virgl over
 * vtest). */
VR_API int vr_fence_fd(struct vr_context *ctx, uint64_t *seq);
/* Waits up to `timeout_ns` (UINT64_MAX: for ever) for fence `seq`. */
VR_API int vr_fence_wait(struct vr_context *ctx, uint64_t seq, uint64_t timeout_ns);

#ifdef __cplusplus
}
#endif

#endif
