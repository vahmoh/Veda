// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The `display` protocol: one [`Session`] per request, for the client on
//! one connection. What a request may do and what it changes, the window
//! manager decides (`compositor::Wm`); this makes the channels and maps
//! the memory that go with it.

use alloc::string::String;
use alloc::vec::Vec;

use compositor::buffers::Buffers;
use proto::display::{
    self as dp, Cursor, DisplayError, Placement, ScreenInfo, WindowInfo, WindowSpec, WindowState, display,
};
use runtime::object::{Channel, Event, Vmo};
use runtime::vm::Mapping;

use crate::state::Compositor;

/// A request of the client on connection `client`, at `now`.
pub(crate) struct Session<'a> {
    pub(crate) comp: &'a mut Compositor,
    pub(crate) client: u64,
    pub(crate) now: u64,
}

impl display::Server for Session<'_> {
    fn create_window(&mut self, spec: WindowSpec) -> Result<(u32, Channel), DisplayError> {
        let (ours, theirs) = Channel::create().map_err(|_| DisplayError::NoMemory)?;
        let id = self.comp.wm.create_window(self.client, spec, self.now)?;
        self.comp.events.insert(id, ours);
        Ok((id, theirs))
    }

    fn attach_buffers(
        &mut self,
        id: u32,
        buffers: Vmo,
        width: u32,
        height: u32,
        stride: u32,
        count: u8,
    ) -> Result<(), DisplayError> {
        let memory = buffers.size().map_err(|_| DisplayError::BadBuffer)?;
        let layout = self.comp.wm.buffer_layout(self.client, id, (width, height), stride, count, memory)?;
        let map = Mapping::new(buffers, layout.bytes().next_multiple_of(4096), abi::map_flags::READ)
            .map_err(|_| DisplayError::NoMemory)?;
        self.comp.wm.attach(self.client, id, Buffers { layout, memory: map })
    }

    fn present(
        &mut self,
        id: u32,
        index: u8,
        damage: Vec<dp::Rect>,
        subsurfaces: Vec<Placement>,
        overlays: Vec<dp::Rect>,
    ) -> Result<(), DisplayError> {
        self.comp.wm.present(self.client, id, index, damage, subsurfaces, overlays)
    }

    fn set_title(&mut self, id: u32, title: String) -> Result<(), DisplayError> {
        self.comp.wm.set_title(self.client, id, title)
    }

    fn set_state(&mut self, id: u32, state: WindowState) -> Result<(), DisplayError> {
        self.comp.wm.set_window_state(self.client, id, state, self.now)
    }

    fn destroy_window(&mut self, id: u32) -> Result<(), DisplayError> {
        self.comp.wm.destroy(self.client, id, self.now)
    }

    fn set_cursor(&mut self, id: u32, cursor: Cursor) -> Result<(), DisplayError> {
        self.comp.wm.set_cursor(self.client, id, cursor)
    }

    fn screen_info(&mut self) -> ScreenInfo {
        self.comp.wm.screen_info()
    }

    fn set_clipboard(&mut self, text: String) -> Result<(), DisplayError> {
        self.comp.wm.set_clipboard(self.client, text)
    }

    fn get_clipboard(&mut self) -> Result<String, DisplayError> {
        self.comp.wm.clipboard(self.client)
    }

    fn end_session(&mut self) -> Result<(), DisplayError> {
        self.comp.wm.end_session(self.client)
    }

    fn set_position(&mut self, id: u32, x: i32, y: i32) -> Result<(), DisplayError> {
        self.comp.wm.set_position(self.client, id, x, y)
    }

    fn list_windows(&mut self) -> Vec<WindowInfo> {
        self.comp.wm.list_windows(self.client)
    }

    fn activate_window(&mut self, id: u32) -> Result<(), DisplayError> {
        self.comp.wm.activate(self.client, id, self.now)
    }

    fn minimize_window(&mut self, id: u32) -> Result<(), DisplayError> {
        self.comp.wm.minimize(self.client, id, self.now)
    }

    fn arrange_window(&mut self, id: u32, arrangement: u32) -> Result<(), DisplayError> {
        self.comp.wm.arrange(self.client, id, arrangement, self.now)
    }

    fn desktop_ready(&mut self) -> Result<(), DisplayError> {
        self.comp.wm.may_ready_desktop(self.client)?;
        if let Some(s) = &mut self.comp.startup {
            s.clear();
        }
        Ok(())
    }

    fn close_window(&mut self, id: u32) -> Result<(), DisplayError> {
        self.comp.wm.close(self.client, id, self.now)
    }

    fn lock(&mut self) -> Result<(), DisplayError> {
        self.comp.wm.lock(self.client, self.now)
    }

    fn unlock(&mut self) -> Result<(), DisplayError> {
        self.comp.wm.unlock(self.client, self.now)
    }

    fn watch_lock(&mut self, events: Channel) -> Result<(), DisplayError> {
        self.comp.wm.may_watch_lock(self.client)?;
        self.comp.watch_lock(events)
    }

    fn set_idle_timeout(&mut self, seconds: u32) -> Result<(), DisplayError> {
        self.comp.wm.set_idle_timeout(self.client, seconds)
    }

    fn keep_awake(&mut self, id: u32, awake: bool) -> Result<(), DisplayError> {
        self.comp.wm.keep_awake(self.client, id, awake)
    }

    fn set_media(&mut self, id: u32, state: Option<dp::MediaState>) -> Result<(), DisplayError> {
        self.comp.wm.set_media(self.client, id, state, self.now)
    }

    fn user_active(&mut self) -> Result<(), DisplayError> {
        self.comp.wm.user_active(self.client, self.now)
    }

    fn set_saver_timeout(&mut self, seconds: u32) -> Result<(), DisplayError> {
        self.comp.wm.set_saver_timeout(self.client, seconds)
    }

    fn start_saver(&mut self) -> Result<(), DisplayError> {
        self.comp.wm.start_saver(self.client, self.now)
    }

    fn stop_saver(&mut self) -> Result<(), DisplayError> {
        self.comp.wm.stop_saver(self.client, self.now)
    }

    fn watch_saver(&mut self, events: Channel) -> Result<(), DisplayError> {
        self.comp.wm.may_watch_saver(self.client)?;
        self.comp.watch_saver(events)
    }

    /// The token is an event of the compositor's making, known by its kernel
    /// object's id, which no process can forge: whoever presents it holds
    /// it, as the agent handed it on.
    fn headless_token(&mut self) -> Result<Event, DisplayError> {
        let token = Event::create().map_err(|_| DisplayError::NoMemory)?;
        self.comp.wm.issue_headless_token(self.client, token.0.koid(), self.now)?;
        Ok(token)
    }

    fn run_headless(&mut self, token: Event) -> Result<(), DisplayError> {
        self.comp.wm.run_headless(self.client, token.0.koid(), self.now)
    }

    fn create_mirror(&mut self, window: u32, source: u32) -> Result<u32, DisplayError> {
        self.comp.wm.create_mirror(self.client, window, source)
    }

    fn set_stage(&mut self, id: u32, stage: dp::Rect) -> Result<(), DisplayError> {
        self.comp.wm.set_stage(self.client, id, stage)
    }

    fn guard(&mut self, id: u32, area: dp::Rect) -> Result<(), DisplayError> {
        self.comp.wm.guard(self.client, id, area)
    }

    fn create_subsurface(&mut self, window: u32, events: Channel) -> Result<u32, DisplayError> {
        let id = self.comp.wm.create_subsurface(self.client, window)?;
        self.comp.subsurface_events.insert(id, events);
        Ok(id)
    }

    fn attach_subsurface_buffer(
        &mut self,
        subsurface: u32,
        buffer: u32,
        memory: Vmo,
        width: u32,
        height: u32,
        stride: u32,
    ) -> Result<(), DisplayError> {
        let bytes = memory.size().map_err(|_| DisplayError::BadBuffer)?;
        let layout = self.comp.wm.subsurface_layout(self.client, subsurface, (width, height), stride, bytes)?;
        let map = Mapping::new(memory, layout.bytes().next_multiple_of(4096), abi::map_flags::READ)
            .map_err(|_| DisplayError::NoMemory)?;
        self.comp.wm.attach_subsurface(self.client, subsurface, buffer, Buffers { layout, memory: map })
    }

    fn detach_subsurface_buffer(&mut self, subsurface: u32, buffer: u32) -> Result<(), DisplayError> {
        self.comp.wm.detach_subsurface(self.client, subsurface, buffer)
    }

    fn present_subsurface(
        &mut self,
        subsurface: u32,
        buffer: u32,
        damage: Vec<dp::Rect>,
    ) -> Result<Option<u32>, DisplayError> {
        // The buffer shown before goes back now if the GPU is done with it.
        if let Some(g) = &self.comp.gpu {
            self.comp.wm.gpu_passed(g.fence_signaled());
        }
        self.comp.wm.present_subsurface(self.client, subsurface, buffer, damage)
    }

    fn destroy_subsurface(&mut self, subsurface: u32) -> Result<(), DisplayError> {
        self.comp.wm.destroy_subsurface(self.client, subsurface)
    }
}
