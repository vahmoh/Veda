// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Safe, owning wrappers around kernel object handles.
//!
//! Every wrapper closes its handle when dropped. Use `into_raw`/`from_raw`
//! to pass handles across FFI or protocol boundaries.

use alloc::vec::Vec;
use core::mem::MaybeUninit;

use abi::{
    Error, HandleBasicInfo, ObjectType, PAGE_SIZE, ProcessInfo, RawHandle, Rights, ThreadInfo, WaitItem, info_topic, nr,
};

use crate::sys::{self, call, call2};

/// An owned handle of any type.
#[derive(Debug)]
#[repr(transparent)]
pub struct Handle(RawHandle);

impl Handle {
    /// Takes ownership of a raw handle value.
    ///
    /// # Safety
    /// `raw` must be a valid handle owned by nobody else (or 0).
    pub const unsafe fn from_raw(raw: RawHandle) -> Handle {
        Handle(raw)
    }

    pub const fn invalid() -> Handle {
        Handle(abi::INVALID_HANDLE)
    }

    pub fn is_valid(&self) -> bool {
        self.0 != abi::INVALID_HANDLE
    }

    pub fn raw(&self) -> RawHandle {
        self.0
    }

    /// Releases ownership without closing.
    pub fn into_raw(self) -> RawHandle {
        let raw = self.0;
        core::mem::forget(self);
        raw
    }

    /// Duplicates the handle, optionally with fewer rights.
    pub fn duplicate(&self, rights: Option<Rights>) -> Result<Handle, Error> {
        let r = rights.map(|r| r.0).unwrap_or(u32::MAX);
        call(nr::HANDLE_DUPLICATE, [self.0 as usize, r as usize, 0, 0, 0, 0]).map(|h| Handle(h as RawHandle))
    }

    /// Waits until any of `signals` is active or `deadline` (monotonic ns)
    /// passes. Returns the active signals.
    pub fn wait(&self, signals: u32, deadline: u64) -> Result<u32, Error> {
        sys::call_waiting(nr::OBJECT_WAIT_ONE, [self.0 as usize, signals as usize, deadline as usize, 0, 0, 0])
            .map(|s| s as u32)
    }

    /// Sets/clears user signals on the object.
    pub fn signal(&self, clear: u32, set: u32) -> Result<(), Error> {
        call(nr::OBJECT_SIGNAL, [self.0 as usize, clear as usize, set as usize, 0, 0, 0]).map(|_| ())
    }

    /// Whether it is one to an object of type `to`, with at least `rights`:
    /// what whoever was sent it asks before counting on that.
    pub fn is_to(&self, to: ObjectType, rights: Rights) -> bool {
        self.basic_info().is_ok_and(|info| info.is_to(to, rights))
    }

    pub fn basic_info(&self) -> Result<HandleBasicInfo, Error> {
        let mut info = HandleBasicInfo::default();
        call(
            nr::OBJECT_INFO,
            [
                self.0 as usize,
                info_topic::HANDLE_BASIC,
                &mut info as *mut _ as usize,
                core::mem::size_of_val(&info),
                0,
                0,
            ],
        )?;
        Ok(info)
    }

    pub fn koid(&self) -> u64 {
        self.basic_info().map(|i| i.koid).unwrap_or(0)
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if self.0 != abi::INVALID_HANDLE {
            let _ = sys::handle_close(self.0);
        }
    }
}

macro_rules! wrapper {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Debug)]
        #[repr(transparent)]
        pub struct $name(pub Handle);

        impl $name {
            pub fn raw(&self) -> RawHandle {
                self.0.raw()
            }
            pub fn into_handle(self) -> Handle {
                self.0
            }
            pub fn from_handle(h: Handle) -> Self {
                $name(h)
            }
            pub fn wait(&self, signals: u32, deadline: u64) -> Result<u32, Error> {
                self.0.wait(signals, deadline)
            }
        }

        impl From<$name> for Handle {
            fn from(v: $name) -> Handle {
                v.0
            }
        }
    };
}

wrapper!(
    /// A channel endpoint.
    Channel
);
wrapper!(
    /// A socket endpoint: one end of a byte stream (see `abi::nr::SOCKET_CREATE`).
    Socket
);
wrapper!(
    /// A memory object.
    Vmo
);
wrapper!(
    /// Supplies memory a page at a time, as it is first touched
    /// (`abi::nr::PAGER_CREATE`).
    Pager
);
wrapper!(
    /// An event (signal word).
    Event
);
wrapper!(
    /// A process.
    Process
);
wrapper!(
    /// A thread.
    Thread
);
wrapper!(
    /// A hardware interrupt bound to this driver.
    Interrupt
);
wrapper!(
    /// A range of I/O ports.
    IoPorts
);
wrapper!(
    /// A hardware resource capability.
    Resource
);
wrapper!(
    /// A port: where the signals of many objects are waited for at once
    /// ([`wait_async`], [`Port::wait_packets`]).
    Port
);
wrapper!(
    /// A virtual machine: a guest-physical address space and its virtual
    /// processors.
    Guest
);
wrapper!(
    /// A virtual processor of a [`Guest`].
    Vcpu
);

/// The bytes [`Channel::read`] first makes room for: most messages fit.
pub const READ_BYTES: usize = 4096;
/// The handles [`Channel::read`] first makes room for.
pub const READ_HANDLES: usize = 16;

/// A message read from a channel.
#[derive(Debug, Default)]
pub struct Message {
    pub bytes: Vec<u8>,
    pub handles: Vec<Handle>,
}

impl Channel {
    pub fn create() -> Result<(Channel, Channel), Error> {
        Channel::create_with(0)
    }

    /// A channel whose endpoints may be duplicated ([`Handle::duplicate`]),
    /// so that several processes hold one: each message written on the
    /// other end is read by one of them (see
    /// [`abi::channel_flags::SHARED`]).
    pub fn create_shared() -> Result<(Channel, Channel), Error> {
        Channel::create_with(abi::channel_flags::SHARED)
    }

    fn create_with(flags: u32) -> Result<(Channel, Channel), Error> {
        let mut out = [0u32; 2];
        call(nr::CHANNEL_CREATE, [out.as_mut_ptr() as usize, flags as usize, 0, 0, 0, 0])?;
        // SAFETY: the kernel just gave us both handles.
        Ok(unsafe { (Channel(Handle::from_raw(out[0])), Channel(Handle::from_raw(out[1]))) })
    }

    /// Sends bytes and transfers ownership of `handles` (consumed even on
    /// error, mirroring the kernel's semantics).
    pub fn write(&self, bytes: &[u8], handles: Vec<Handle>) -> Result<(), Error> {
        let raws: Vec<RawHandle> = handles.into_iter().map(Handle::into_raw).collect();
        call(
            nr::CHANNEL_WRITE,
            [self.raw() as usize, bytes.as_ptr() as usize, bytes.len(), raws.as_ptr() as usize, raws.len(), 0],
        )
        .map(|_| ())
    }

    /// Reads one message into the given buffers. On `BufferTooSmall`, returns
    /// the required sizes in the error payload via [`Channel::read`].
    pub fn read_into(
        &self,
        bytes: &mut [u8],
        handles: &mut [RawHandle],
    ) -> Result<(usize, usize), (Error, usize, usize)> {
        let mut actual = [0u32; 2];
        let r = call(
            nr::CHANNEL_READ,
            [
                self.raw() as usize,
                bytes.as_mut_ptr() as usize,
                bytes.len(),
                handles.as_mut_ptr() as usize,
                handles.len(),
                actual.as_mut_ptr() as usize,
            ],
        );
        match r {
            Ok(_) => Ok((actual[0] as usize, actual[1] as usize)),
            Err(e) => Err((e, actual[0] as usize, actual[1] as usize)),
        }
    }

    /// Reads one message of any size without blocking. The buffers are
    /// sized for most messages ([`READ_BYTES`], [`READ_HANDLES`]); a larger
    /// one takes a second read into buffers of exactly its size. Neither is
    /// cleared first: they are filled from what the kernel writes. Memory
    /// for them is waited for when there is none: a service would else take
    /// the client whose message it cannot read for one that has gone.
    pub fn read(&self) -> Result<Message, Error> {
        let mut bytes: Vec<u8> = Vec::with_capacity(READ_BYTES);
        let mut raws: Vec<RawHandle> = Vec::with_capacity(READ_HANDLES);
        let mut touched = false;
        loop {
            let (byte_room, handle_room) = (bytes.capacity(), raws.capacity());
            let mut actual = [0u32; 2];
            let r = call(
                nr::CHANNEL_READ,
                [
                    self.raw() as usize,
                    bytes.as_mut_ptr() as usize,
                    byte_room,
                    raws.as_mut_ptr() as usize,
                    handle_room,
                    actual.as_mut_ptr() as usize,
                ],
            );
            let (n, h) = (actual[0] as usize, actual[1] as usize);
            match r {
                Ok(_) => {
                    if n > byte_room || h > handle_room {
                        // Not what the kernel does; nothing to trust.
                        return Err(Error::Internal);
                    }
                    // SAFETY: the kernel wrote the message's `n` bytes and
                    // `h` handles, which fit (checked above), to the start
                    // of the buffers.
                    unsafe {
                        bytes.set_len(n);
                        raws.set_len(h);
                    }
                    // SAFETY: the kernel transferred these handles to us.
                    let handles = raws.into_iter().map(|r| unsafe { Handle::from_raw(r) }).collect();
                    return Ok(Message { bytes, handles });
                }
                Err(Error::BufferTooSmall) if n > byte_room || h > handle_room => {
                    // The message stays queued: room for all of it.
                    bytes.reserve_exact(n);
                    raws.reserve_exact(h);
                    touched = false;
                }
                Err(Error::NoMemory) if !touched => {
                    // It stays queued here too. The kernel refuses a call
                    // the pages it finds no memory for, but makes room for
                    // those a program touches itself.
                    touched = true;
                    touch(bytes.spare_capacity_mut());
                    touch(raws.spare_capacity_mut());
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Blocks until a message arrives (or the peer closes), then reads it.
    pub fn read_blocking(&self, deadline: u64) -> Result<Message, Error> {
        loop {
            match self.read() {
                Err(Error::ShouldWait) => {
                    let s = self.wait(abi::signals::READABLE | abi::signals::PEER_CLOSED, deadline)?;
                    if s & abi::signals::READABLE == 0 && s & abi::signals::PEER_CLOSED != 0 {
                        return Err(Error::PeerClosed);
                    }
                }
                other => return other,
            }
        }
    }
}

/// Writes to every page of `buffer`, so that the system has provided each.
fn touch<T: Default>(buffer: &mut [MaybeUninit<T>]) {
    let a_page = (PAGE_SIZE / size_of::<T>()).max(1);
    let last = buffer.len().checked_sub(1);
    for i in (0..buffer.len()).step_by(a_page).chain(last) {
        // SAFETY: a place in the buffer, which holds nothing yet.
        unsafe { buffer[i].as_mut_ptr().write_volatile(T::default()) };
    }
}

impl Socket {
    /// A connected pair of endpoints.
    pub fn create() -> Result<(Socket, Socket), Error> {
        let mut out = [0u32; 2];
        call(nr::SOCKET_CREATE, [out.as_mut_ptr() as usize, 0, 0, 0, 0, 0])?;
        // SAFETY: the kernel just gave us both handles.
        Ok(unsafe { (Socket(Handle::from_raw(out[0])), Socket(Handle::from_raw(out[1]))) })
    }

    /// Writes as much of `data` as fits without blocking and returns how
    /// much that was (`ShouldWait` if nothing fits; writes of at most
    /// `abi::SOCKET_ATOMIC_WRITE` bytes go in whole or not at all).
    pub fn write(&self, data: &[u8]) -> Result<usize, Error> {
        call(nr::SOCKET_WRITE, [self.raw() as usize, data.as_ptr() as usize, data.len(), 0, 0, 0])
    }

    /// Reads what is buffered, up to `buf.len()` bytes, without blocking.
    /// `PeerClosed` marks the end of the stream. Handles that came with the
    /// bytes are closed.
    pub fn read(&self, buf: &mut [u8]) -> Result<usize, Error> {
        call(nr::SOCKET_READ, [self.raw() as usize, buf.as_mut_ptr() as usize, buf.len(), 0, 0, 0])
    }

    /// [`write`](Self::write), with `handles` going with the first byte of
    /// `data` (which there must be): they come out with the read that
    /// reaches it. They are consumed even on error (closed when no byte
    /// goes).
    pub fn write_with(&self, data: &[u8], handles: Vec<Handle>) -> Result<usize, Error> {
        let raws: Vec<RawHandle> = handles.into_iter().map(Handle::into_raw).collect();
        call(
            nr::SOCKET_WRITE,
            [self.raw() as usize, data.as_ptr() as usize, data.len(), raws.as_ptr() as usize, raws.len(), 0],
        )
    }

    /// [`read`](Self::read), and the handles that came with the bytes it
    /// read (those of one write at most: the read ends before the next
    /// write's): up to `cap` of them, and how many more were closed.
    pub fn read_with(&self, buf: &mut [u8], cap: usize) -> Result<(usize, Vec<Handle>, usize), Error> {
        let cap = cap.min(abi::CHANNEL_MAX_HANDLES);
        let mut raws: Vec<RawHandle> = alloc::vec![abi::INVALID_HANDLE; cap];
        let mut actual = [0u32; 2];
        let n = call(
            nr::SOCKET_READ,
            [
                self.raw() as usize,
                buf.as_mut_ptr() as usize,
                buf.len(),
                raws.as_mut_ptr() as usize,
                cap,
                actual.as_mut_ptr() as usize,
            ],
        )?;
        let got = (actual[0] as usize).min(cap);
        // SAFETY: the kernel put these handles in our table for us.
        let handles = raws[..got].iter().map(|&r| unsafe { Handle::from_raw(r) }).collect();
        Ok((n, handles, actual[1] as usize))
    }

    /// Copies what [`read`](Self::read) would read into `buf`, and leaves
    /// it to be read.
    pub fn peek(&self, buf: &mut [u8]) -> Result<usize, Error> {
        call(nr::SOCKET_PEEK, [self.raw() as usize, buf.as_mut_ptr() as usize, buf.len(), 0, 0, 0])
    }

    /// Writes all of `data`, waiting for room as needed.
    pub fn write_all(&self, mut data: &[u8]) -> Result<(), Error> {
        use abi::signals::{PEER_CLOSED, WRITABLE};
        while !data.is_empty() {
            match self.write(data) {
                Ok(n) => data = &data[n..],
                Err(Error::ShouldWait) => {
                    self.wait(WRITABLE | PEER_CLOSED, abi::DEADLINE_INFINITE)?;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Reads at least one byte, waiting until there is one; `Ok(0)` at the
    /// end of the stream.
    pub fn read_blocking(&self, buf: &mut [u8]) -> Result<usize, Error> {
        use abi::signals::{PEER_CLOSED, PEER_WRITE_DISABLED, READABLE};
        loop {
            match self.read(buf) {
                Err(Error::ShouldWait) => {
                    self.wait(READABLE | PEER_CLOSED | PEER_WRITE_DISABLED, abi::DEADLINE_INFINITE)?;
                }
                Err(Error::PeerClosed) => return Ok(0),
                other => return other,
            }
        }
    }

    /// Stops writing from this endpoint (the peer reads the end of the
    /// stream once it has read what is buffered).
    pub fn shutdown(&self) -> Result<(), Error> {
        self.stop(abi::shutdown_flags::WRITE)
    }

    /// Stops reading at this endpoint, once what is buffered is read (the
    /// peer's writes fail).
    pub fn shutdown_read(&self) -> Result<(), Error> {
        self.stop(abi::shutdown_flags::READ)
    }

    fn stop(&self, what: u32) -> Result<(), Error> {
        call(nr::SOCKET_SHUTDOWN, [self.raw() as usize, what as usize, 0, 0, 0, 0]).map(|_| ())
    }

    /// Bytes buffered for reading here, and bytes a write would accept now.
    pub fn info(&self) -> Result<abi::SocketInfo, Error> {
        let mut info = abi::SocketInfo::default();
        call(
            nr::OBJECT_INFO,
            [self.raw() as usize, info_topic::SOCKET, &mut info as *mut _ as usize, size_of_val(&info), 0, 0],
        )?;
        Ok(info)
    }

    /// Another handle to the same endpoint, with all rights or `rights`.
    pub fn duplicate(&self, rights: Option<Rights>) -> Result<Socket, Error> {
        self.0.duplicate(rights).map(Socket)
    }
}

impl Vmo {
    pub fn create(size: usize) -> Result<Vmo, Error> {
        call(nr::VMO_CREATE, [size, 0, 0, 0, 0, 0]).map(|h| Vmo(Handle(h as RawHandle)))
    }

    pub fn create_committed(size: usize) -> Result<Vmo, Error> {
        Vmo::create_with(size, abi::vmo_flags::COMMIT)
    }

    /// Memory as `flags` ([`abi::vmo_flags`]) ask: committed now,
    /// write-combining.
    pub fn create_with(size: usize, flags: usize) -> Result<Vmo, Error> {
        call(nr::VMO_CREATE, [size, flags, 0, 0, 0, 0]).map(|h| Vmo(Handle(h as RawHandle)))
    }

    pub fn create_physical(res: &Resource, paddr: u64, size: usize, cache: usize) -> Result<Vmo, Error> {
        call(nr::VMO_CREATE_PHYSICAL, [res.raw() as usize, paddr as usize, size, cache, 0, 0])
            .map(|h| Vmo(Handle(h as RawHandle)))
    }

    pub fn create_contiguous(res: &Resource, size: usize) -> Result<Vmo, Error> {
        call(nr::VMO_CREATE_CONTIGUOUS, [res.raw() as usize, size, 0, 0, 0, 0]).map(|h| Vmo(Handle(h as RawHandle)))
    }

    /// Like [`Vmo::create_contiguous`], below 4 GiB (for devices that can
    /// only address 32 bits).
    pub fn create_contiguous_below_4g(res: &Resource, size: usize) -> Result<Vmo, Error> {
        Vmo::create_dma(res, size, abi::dma_flags::BELOW_4G)
    }

    /// Physically contiguous memory for a device, as `flags`
    /// ([`abi::dma_flags`]) ask: below 4 GiB, write-combining.
    pub fn create_dma(res: &Resource, size: usize, flags: usize) -> Result<Vmo, Error> {
        call(nr::VMO_CREATE_CONTIGUOUS, [res.raw() as usize, size, flags, 0, 0, 0]).map(|h| Vmo(Handle(h as RawHandle)))
    }

    pub fn size(&self) -> Result<usize, Error> {
        call(nr::VMO_GET_SIZE, [self.raw() as usize, 0, 0, 0, 0, 0])
    }

    /// Its size, what is committed of it, and whether this process made it.
    pub fn info(&self) -> Result<abi::VmoInfo, Error> {
        let mut info = abi::VmoInfo::default();
        let len = size_of_val(&info);
        call(nr::OBJECT_INFO, [self.raw() as usize, info_topic::VMO, &mut info as *mut _ as usize, len, 0, 0])?;
        Ok(info)
    }

    /// A VMO for `size` bytes (rounded up to pages) of this physical VMO's
    /// memory from `offset` (page-aligned): the same memory, with this
    /// handle's rights (`vmo_create_slice`).
    pub fn slice(&self, offset: usize, size: usize) -> Result<Vmo, Error> {
        call(nr::VMO_CREATE_SLICE, [self.raw() as usize, offset, size, 0, 0, 0]).map(|h| Vmo(Handle(h as RawHandle)))
    }

    /// Grows the VMO to `size` bytes, rounded up to pages, which read as
    /// zeros (`vmo_set_size`: VMOs never shrink).
    pub fn set_size(&self, size: usize) -> Result<(), Error> {
        call(nr::VMO_SET_SIZE, [self.raw() as usize, size, 0, 0, 0, 0]).map(|_| ())
    }

    pub fn read(&self, offset: usize, buf: &mut [u8]) -> Result<(), Error> {
        call(nr::VMO_READ, [self.raw() as usize, offset, buf.as_mut_ptr() as usize, buf.len(), 0, 0]).map(|_| ())
    }

    pub fn write(&self, offset: usize, buf: &[u8]) -> Result<(), Error> {
        call(nr::VMO_WRITE, [self.raw() as usize, offset, buf.as_ptr() as usize, buf.len(), 0, 0]).map(|_| ())
    }

    pub fn phys_addr(&self, offset: usize) -> Result<u64, Error> {
        call(nr::VMO_PHYS_ADDR, [self.raw() as usize, offset, 0, 0, 0, 0]).map(|a| a as u64)
    }

    /// The physical addresses of the pages from `offset` (page-aligned),
    /// one per element of `out`, committed first: for a device to reach
    /// them (`res` is a DMA resource).
    pub fn pages(&self, res: &Resource, offset: usize, out: &mut [u64]) -> Result<(), Error> {
        call(nr::VMO_PAGES, [res.raw() as usize, self.raw() as usize, offset, out.len(), out.as_mut_ptr() as usize, 0])
            .map(|_| ())
    }

    /// Maps the VMO into the current process; see [`crate::vm::map`].
    pub fn map(&self, offset: usize, len: usize, flags: usize) -> Result<usize, Error> {
        crate::vm::map(None, self, offset, len, 0, flags)
    }
}

impl Pager {
    /// A pager of this process's (`res` is a pager resource).
    pub fn create(res: &Resource) -> Result<Pager, Error> {
        call(nr::PAGER_CREATE, [res.raw() as usize, 0, 0, 0, 0, 0]).map(|h| Pager(Handle(h as RawHandle)))
    }

    /// Memory of `size` bytes whose pages this pager supplies, and which
    /// `key` names in its requests (`pager_create_vmo`).
    pub fn create_vmo(&self, size: usize, key: u64) -> Result<Vmo, Error> {
        call(nr::PAGER_CREATE_VMO, [self.raw() as usize, size, key as usize, 0, 0, 0])
            .map(|h| Vmo(Handle(h as RawHandle)))
    }

    /// Another handle to the memory of `key`; `NotFound` once nobody uses
    /// it (`pager_open_vmo`).
    pub fn open_vmo(&self, key: u64) -> Result<Vmo, Error> {
        call(nr::PAGER_OPEN_VMO, [self.raw() as usize, key as usize, 0, 0, 0, 0]).map(|h| Vmo(Handle(h as RawHandle)))
    }

    /// Takes the requests that wait, as many as `out` holds (at most
    /// `abi::PAGER_TAKE_MAX`), oldest first: how many (`pager_take`).
    pub fn take(&self, out: &mut [abi::PagerRequest]) -> Result<usize, Error> {
        let max = out.len().min(abi::PAGER_TAKE_MAX);
        call(nr::PAGER_TAKE, [self.raw() as usize, out.as_mut_ptr() as usize, max, 0, 0, 0])
    }

    /// Gives the memory of `key` its pages from `offset` on, whose bytes
    /// are `data` (`pager_supply`).
    pub fn supply(&self, key: u64, offset: u64, data: &[u8]) -> Result<(), Error> {
        let args = [self.raw() as usize, key as usize, offset as usize, data.as_ptr() as usize, data.len(), 0];
        call(nr::PAGER_SUPPLY, args).map(|_| ())
    }

    /// The `len` bytes of pages of the memory of `key` from `offset` on
    /// cannot be had (`pager_fail`).
    pub fn fail(&self, key: u64, offset: u64, len: u64) -> Result<(), Error> {
        call(nr::PAGER_FAIL, [self.raw() as usize, key as usize, offset as usize, len as usize, 0, 0]).map(|_| ())
    }

    /// The bytes of the memory of `key` from `offset` on are `data` now, in
    /// its pages that are there too (`pager_update`).
    pub fn update(&self, key: u64, offset: u64, data: &[u8]) -> Result<(), Error> {
        let args = [self.raw() as usize, key as usize, offset as usize, data.as_ptr() as usize, data.len(), 0];
        call(nr::PAGER_UPDATE, args).map(|_| ())
    }

    /// The `len` bytes of the memory of `key` from `offset` on are zeros
    /// now, in its pages that are there too (`pager_update`).
    pub fn clear(&self, key: u64, offset: u64, len: u64) -> Result<(), Error> {
        call(nr::PAGER_UPDATE, [self.raw() as usize, key as usize, offset as usize, 0, len as usize, 0]).map(|_| ())
    }
}

impl Port {
    pub fn create() -> Result<Port, Error> {
        call(nr::PORT_CREATE, [0; 6]).map(|h| Port(Handle(h as RawHandle)))
    }

    /// Waits until the port holds a packet or `deadline` passes, and takes
    /// as many as `out` holds (at most `abi::PORT_WAIT_MAX`), oldest
    /// first: how many. `TimedOut` if the deadline passed.
    pub fn wait_packets(&self, out: &mut [abi::PortPacket], deadline: u64) -> Result<usize, Error> {
        let max = out.len().min(abi::PORT_WAIT_MAX);
        sys::call_waiting(nr::PORT_WAIT, [self.raw() as usize, out.as_mut_ptr() as usize, max, deadline as usize, 0, 0])
    }
}

/// Has `port` get a packet with `key` once any of `signals` is active on
/// `handle`'s object (at once, if one is): one packet, then register again
/// for more (`abi::nr::OBJECT_WAIT_ASYNC`).
pub fn wait_async(handle: RawHandle, port: &Port, key: u64, signals: u32) -> Result<(), Error> {
    call(nr::OBJECT_WAIT_ASYNC, [handle as usize, port.raw() as usize, key as usize, signals as usize, 0, 0])
        .map(|_| ())
}

/// Undoes the registrations of `key` with `port` on `handle`'s object, and
/// drops the packets of `key` the port holds.
pub fn wait_async_cancel(handle: RawHandle, port: &Port, key: u64) -> Result<(), Error> {
    call(nr::OBJECT_WAIT_ASYNC_CANCEL, [handle as usize, port.raw() as usize, key as usize, 0, 0, 0]).map(|_| ())
}

impl Event {
    pub fn create() -> Result<Event, Error> {
        call(nr::EVENT_CREATE, [0; 6]).map(|h| Event(Handle(h as RawHandle)))
    }

    pub fn signal(&self) -> Result<(), Error> {
        self.0.signal(0, abi::signals::SIGNALED)
    }

    pub fn clear(&self) -> Result<(), Error> {
        self.0.signal(abi::signals::SIGNALED, 0)
    }
}

impl Thread {
    /// The thread's state, priority and processor time.
    pub fn info(&self) -> Result<ThreadInfo, Error> {
        let mut info = ThreadInfo::default();
        call(
            nr::OBJECT_INFO,
            [
                self.raw() as usize,
                info_topic::THREAD,
                &mut info as *mut _ as usize,
                core::mem::size_of_val(&info),
                0,
                0,
            ],
        )?;
        Ok(info)
    }
}

impl Process {
    pub fn info(&self) -> Result<ProcessInfo, Error> {
        let mut info = ProcessInfo::default();
        call(
            nr::OBJECT_INFO,
            [
                self.raw() as usize,
                info_topic::PROCESS,
                &mut info as *mut _ as usize,
                core::mem::size_of_val(&info),
                0,
                0,
            ],
        )?;
        Ok(info)
    }

    pub fn kill(&self) -> Result<(), Error> {
        call(nr::PROCESS_KILL, [self.raw() as usize, 0, 0, 0, 0, 0]).map(|_| ())
    }

    /// Ends the process as POSIX signal `signal` (1 to 64) ends a program
    /// that does not handle it: whoever waits for it sees that signal.
    pub fn kill_with_signal(&self, signal: u32) -> Result<(), Error> {
        call(nr::PROCESS_KILL, [self.raw() as usize, 0, signal as usize, 0, 0, 0]).map(|_| ())
    }

    /// A handle to the calling process.
    pub fn current() -> Result<Process, Error> {
        call(nr::PROCESS_SELF, [0; 6]).map(|h| Process(Handle(h as RawHandle)))
    }

    /// Sends the process POSIX signal `signal` (1 to 64), and with
    /// `abi::kill_flags::DESCENDANTS` every process it started that still
    /// runs (and those they started): its job, as a terminal's Ctrl+C
    /// signals it. A process that takes signals acts on it as it will; one
    /// that does not is ended if the signal ends a process by default.
    pub fn signal(&self, signal: usize, flags: usize) -> Result<(), Error> {
        call(nr::PROCESS_SIGNAL, [self.raw() as usize, signal, flags, 0, 0, 0]).map(|_| ())
    }

    /// Kills the process and every process it started that still runs
    /// (and those they started): its job. Once it has ended, what it left
    /// running is its parent's (`abi::kill_flags::DESCENDANTS`).
    pub fn kill_tree(&self) -> Result<(), Error> {
        call(nr::PROCESS_KILL, [self.raw() as usize, abi::kill_flags::DESCENDANTS, 0, 0, 0, 0]).map(|_| ())
    }

    /// Waits for the process to terminate and returns its exit code.
    pub fn join(&self, deadline: u64) -> Result<i64, Error> {
        self.wait(abi::signals::TERMINATED, deadline)?;
        Ok(self.info()?.exit_code)
    }
}

impl Interrupt {
    pub fn create(res: &Resource, irq: usize, flags: usize) -> Result<Interrupt, Error> {
        call(nr::IRQ_CREATE, [res.raw() as usize, irq, flags, 0, 0, 0]).map(|h| Interrupt(Handle(h as RawHandle)))
    }

    /// Allocates an MSI vector for PCI function `device` (its requester
    /// id, which the PCI resource names), of which it may have `limit` at
    /// once; returns the interrupt and the address/data pair to program
    /// into the device.
    pub fn create_msi(res: &Resource, device: u16, limit: u32) -> Result<(Interrupt, abi::MsiInfo), Error> {
        let mut info = abi::MsiInfo::default();
        let args = [res.raw() as usize, device as usize, limit as usize, &mut info as *mut _ as usize, 0, 0];
        let h = call(nr::MSI_CREATE, args)?;
        Ok((Interrupt(Handle(h as RawHandle)), info))
    }

    /// An interrupt the caller raises itself ([`Interrupt::raise`]), for a
    /// line of a controller it drives: an edge, or a level-triggered one,
    /// raised until it is ended, which signals `ended`. Whoever it is for
    /// gets a duplicate without `SIGNAL`, which raising takes.
    pub fn create_software(level: bool, ended: Option<&Event>) -> Result<Interrupt, Error> {
        let flags = if level { abi::irq_flags::LEVEL } else { 0 };
        let ended = ended.map_or(abi::INVALID_HANDLE, |e| e.raw());
        call(nr::IRQ_CREATE_SOFTWARE, [flags, ended as usize, 0, 0, 0, 0]).map(|h| Interrupt(Handle(h as RawHandle)))
    }

    /// Raises an interrupt made by [`Interrupt::create_software`].
    pub fn raise(&self) -> Result<(), Error> {
        call(nr::IRQ_RAISE, [self.raw() as usize, 0, 0, 0, 0, 0]).map(|_| ())
    }

    /// Re-arms the interrupt after servicing the device.
    pub fn ack(&self) -> Result<(), Error> {
        call(nr::IRQ_ACK, [self.raw() as usize, 0, 0, 0, 0, 0]).map(|_| ())
    }

    /// Blocks until the interrupt fires.
    pub fn wait_irq(&self, deadline: u64) -> Result<(), Error> {
        self.wait(abi::signals::SIGNALED, deadline).map(|_| ())
    }
}

impl IoPorts {
    pub fn create(res: &Resource, base: u16, count: u16) -> Result<IoPorts, Error> {
        call(nr::IOPORT_CREATE, [res.raw() as usize, base as usize, count as usize, 0, 0, 0])
            .map(|h| IoPorts(Handle(h as RawHandle)))
    }

    pub fn in8(&self, port: u16) -> u8 {
        call(nr::IOPORT_READ, [self.raw() as usize, port as usize, 1, 0, 0, 0]).unwrap_or(0xFF) as u8
    }

    pub fn in16(&self, port: u16) -> u16 {
        call(nr::IOPORT_READ, [self.raw() as usize, port as usize, 2, 0, 0, 0]).unwrap_or(0xFFFF) as u16
    }

    pub fn in32(&self, port: u16) -> u32 {
        call(nr::IOPORT_READ, [self.raw() as usize, port as usize, 4, 0, 0, 0]).unwrap_or(u32::MAX as usize) as u32
    }

    pub fn out8(&self, port: u16, v: u8) {
        let _ = call(nr::IOPORT_WRITE, [self.raw() as usize, port as usize, 1, v as usize, 0, 0]);
    }

    pub fn out16(&self, port: u16, v: u16) {
        let _ = call(nr::IOPORT_WRITE, [self.raw() as usize, port as usize, 2, v as usize, 0, 0]);
    }

    pub fn out32(&self, port: u16, v: u32) {
        let _ = call(nr::IOPORT_WRITE, [self.raw() as usize, port as usize, 4, v as usize, 0, 0]);
    }
}

impl Resource {
    /// Derives a narrower resource (see `abi::resource_kind`).
    pub fn create(&self, kind: usize, base: u64, size: u64) -> Result<Resource, Error> {
        call(nr::RESOURCE_CREATE, [self.raw() as usize, kind, base as usize, size as usize, 0, 0])
            .map(|h| Resource(Handle(h as RawHandle)))
    }

    pub fn duplicate(&self) -> Result<Resource, Error> {
        self.0.duplicate(None).map(Resource)
    }
}

impl Guest {
    /// A virtual machine that will have `cpus` processors (a hypervisor
    /// resource allows it).
    pub fn create(res: &Resource, cpus: u32) -> Result<Guest, Error> {
        call(nr::GUEST_CREATE, [res.raw() as usize, cpus as usize, 0, 0, 0, 0]).map(|h| Guest(Handle(h as RawHandle)))
    }

    /// Makes `len` bytes of `vmo` from `offset` the guest's memory at
    /// `gpa`, with the access `flags` give (`abi::map_flags`).
    pub fn map(&self, vmo: &Vmo, offset: usize, len: usize, gpa: u64, flags: usize) -> Result<(), Error> {
        call(nr::GUEST_MAP, [self.raw() as usize, vmo.raw() as usize, offset, len, gpa as usize, flags]).map(|_| ())
    }

    /// Removes the guest's memory in `[gpa, gpa+len)` (whole mappings).
    pub fn unmap(&self, gpa: u64, len: usize) -> Result<(), Error> {
        call(nr::GUEST_UNMAP, [self.raw() as usize, gpa as usize, len, 0, 0, 0]).map(|_| ())
    }

    /// A virtual processor with id `id` (its interrupt controller's: the
    /// local APIC's on AMD64), in `state`.
    pub fn create_vcpu(&self, id: u32, state: &abi::VcpuState) -> Result<Vcpu, Error> {
        call(nr::VCPU_CREATE, [self.raw() as usize, id as usize, state as *const _ as usize, 0, 0, 0])
            .map(|h| Vcpu(Handle(h as RawHandle)))
    }

    /// Gives the guest PCI function `device` (a requester id, which the
    /// PCI resource names): its DMA reaches the guest's memory, and only
    /// that, until the guest ends.
    pub fn attach_device(&self, res: &Resource, device: u16) -> Result<(), Error> {
        call(nr::GUEST_ATTACH_DEVICE, [self.raw() as usize, res.raw() as usize, device as usize, 0, 0, 0]).map(|_| ())
    }
}

impl Vcpu {
    /// Runs the virtual processor until it needs the monitor; `exit` brings
    /// the answer to the last exit and takes the next (see
    /// `abi::VcpuExit`).
    pub fn run(&self, exit: &mut abi::VcpuExit) -> Result<(), Error> {
        call(nr::VCPU_RUN, [self.raw() as usize, exit as *mut _ as usize, 0, 0, 0, 0]).map(|_| ())
    }

    /// Raises interrupt `vector` at the virtual processor's interrupt
    /// controller.
    pub fn interrupt(&self, vector: u8) -> Result<(), Error> {
        call(nr::VCPU_INTERRUPT, [self.raw() as usize, vector as usize, 0, 0, 0, 0]).map(|_| ())
    }

    /// Makes `irq` raise `vector` at the virtual processor's interrupt
    /// controller, rather than signal, from now on (a level-triggered line
    /// masked until the guest's end-of-interrupt); vector 0 makes it signal
    /// again.
    pub fn bind_interrupt(&self, irq: &Interrupt, vector: u8) -> Result<(), Error> {
        call(nr::VCPU_BIND_INTERRUPT, [self.raw() as usize, irq.raw() as usize, vector as usize, 0, 0, 0]).map(|_| ())
    }

    /// The registers, while no thread runs the virtual processor.
    pub fn state(&self) -> Result<abi::VcpuState, Error> {
        let mut state = abi::VcpuState::default();
        call(nr::VCPU_READ_STATE, [self.raw() as usize, &mut state as *mut _ as usize, 0, 0, 0, 0])?;
        Ok(state)
    }
}

/// Waits on several objects at once. Returns the number of satisfied items;
/// each item's `observed` field is filled in.
pub fn wait_many(items: &mut [WaitItem], deadline: u64) -> Result<usize, Error> {
    sys::call_waiting(nr::OBJECT_WAIT_MANY, [items.as_mut_ptr() as usize, items.len(), deadline as usize, 0, 0, 0])
}

/// Reads the kernel log starting at `offset`; returns bytes read and the next
/// offset.
pub fn log_read(offset: u64, buf: &mut [u8]) -> Result<(usize, u64), Error> {
    call2(nr::LOG_READ, [offset as usize, buf.as_mut_ptr() as usize, buf.len(), 0, 0, 0])
        .map(|(n, next)| (n, next as u64))
}

/// Information about the calling process.
pub fn process_self_info() -> Result<ProcessInfo, Error> {
    let mut info = ProcessInfo::default();
    let len = core::mem::size_of_val(&info);
    call(
        nr::OBJECT_INFO,
        [abi::INVALID_HANDLE as usize, info_topic::PROCESS, &mut info as *mut _ as usize, len, 0, 0],
    )?;
    Ok(info)
}

/// What the calling process made that is still there, whoever has it now.
pub fn made() -> Result<abi::MadeInfo, Error> {
    let mut info = abi::MadeInfo::default();
    let len = size_of_val(&info);
    call(nr::OBJECT_INFO, [abi::INVALID_HANDLE as usize, info_topic::MADE, &mut info as *mut _ as usize, len, 0, 0])?;
    Ok(info)
}

/// Lists processes (up to `out.len()`); returns the total number.
pub fn process_list(out: &mut [ProcessInfo]) -> Result<usize, Error> {
    call(nr::PROCESS_LIST, [out.as_mut_ptr() as usize, out.len(), 0, 0, 0, 0])
}

pub fn system_info() -> Result<abi::SystemInfo, Error> {
    let mut info = abi::SystemInfo::default();
    call(nr::SYSTEM_INFO, [&mut info as *mut _ as usize, 0, 0, 0, 0, 0])?;
    Ok(info)
}

pub fn power(resource: &Resource, action: usize) -> Result<(), Error> {
    call(nr::SYSTEM_POWER, [resource.raw() as usize, action, 0, 0, 0, 0]).map(|_| ())
}

/// The most bytes one `random` system call gives.
const RANDOM_CHUNK: usize = 4096;

/// Fills `buf` with output of the kernel's cryptographically secure
/// generator. A shortage of kernel memory is waited out briefly (a few
/// tries, a millisecond apart); then, or for any other error, the error is
/// returned and `buf` must not be used.
pub fn try_random_bytes(buf: &mut [u8]) -> Result<(), Error> {
    const TRIES: u32 = 5;
    for chunk in buf.chunks_mut(RANDOM_CHUNK) {
        let mut tries = 0;
        loop {
            match call(nr::RANDOM, [chunk.as_mut_ptr() as usize, chunk.len(), 0, 0, 0, 0]) {
                Ok(_) => break,
                Err(Error::NoMemory) if tries + 1 < TRIES => {
                    tries += 1;
                    crate::time::sleep(crate::time::Duration::from_millis(1));
                }
                Err(e) => return Err(e),
            }
        }
    }
    Ok(())
}

/// Fills `buf` with output of the kernel's cryptographically secure
/// generator, or ends the program if there is none to be had
/// ([`try_random_bytes`] says why): it never returns with bytes that are
/// not random, which keys, nonces and address-space layouts made from them
/// would not survive.
pub fn random_bytes(buf: &mut [u8]) {
    if let Err(e) = try_random_bytes(buf) {
        crate::io::log_without_allocating(format_args!("cannot get random bytes ({e:?}): ending the program\n"));
        crate::sys::process_exit(abi::EXIT_CODE_PANICKED);
    }
}

pub fn process_open(resource: &Resource, koid: u64) -> Result<Process, Error> {
    call(nr::PROCESS_OPEN, [resource.raw() as usize, koid as usize, 0, 0, 0, 0])
        .map(|h| Process(Handle(h as RawHandle)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_buffer_is_touched_on_every_page_it_has_a_part_of() {
        for len in [0, 1, PAGE_SIZE - 1, PAGE_SIZE, PAGE_SIZE + 1, 3 * PAGE_SIZE + 7] {
            let mut buffer: Vec<MaybeUninit<u8>> = alloc::vec![MaybeUninit::new(1); len];
            touch(&mut buffer);
            // SAFETY: all of it was written.
            let at: Vec<usize> = (0..len).filter(|&i| unsafe { buffer[i].assume_init() } == 0).collect();
            // Wherever its first page starts, none lies between two of the
            // places, or after the last.
            assert!(at.windows(2).all(|w| w[1] - w[0] <= PAGE_SIZE), "{len} bytes: {at:?}");
            assert_eq!((at.first(), at.last()), ((len > 0).then_some(&0), len.checked_sub(1).as_ref()));
        }
    }
}
