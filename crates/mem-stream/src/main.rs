#![no_std]
#![no_main]

//! Isolated active object exposing `ByteSink`, `ByteSource`, and `MemStreamControl`.

use cos_sdk::{ByteSink, ByteSource, IpcError};
use mem_stream::{MEM_STREAM_INTERFACES, MemStreamControl, dispatch_mem_stream};

const CAPACITY: usize = 8 * 1024;

struct MemStream {
    data: [u8; CAPACITY],
    len: usize,
    read_pos: usize,
    max_chunk: usize,
}

impl MemStream {
    const fn new() -> Self {
        Self {
            data: [0; CAPACITY],
            len: 0,
            read_pos: 0,
            max_chunk: 0,
        }
    }

    fn cap_chunk(&self, n: usize) -> usize {
        if self.max_chunk == 0 {
            n
        } else {
            n.min(self.max_chunk)
        }
    }
}

impl ByteSink for MemStream {
    fn write(&mut self, data: &[u8]) -> Result<u32, IpcError> {
        let free = CAPACITY - self.len;
        let n = self.cap_chunk(data.len().min(free));
        self.data[self.len..self.len + n].copy_from_slice(&data[..n]);
        self.len += n;
        Ok(n as u32)
    }
}

impl ByteSource for MemStream {
    fn read(&mut self, buf: &mut [u8]) -> Result<u32, IpcError> {
        let avail = self.len - self.read_pos;
        let n = self.cap_chunk(buf.len().min(avail));
        buf[..n].copy_from_slice(&self.data[self.read_pos..self.read_pos + n]);
        self.read_pos += n;
        Ok(n as u32)
    }
}

impl MemStreamControl for MemStream {
    fn len(&mut self) -> Result<u32, IpcError> {
        Ok(self.len as u32)
    }

    fn clear(&mut self) -> Result<(), IpcError> {
        self.len = 0;
        self.read_pos = 0;
        Ok(())
    }

    fn reset_read(&mut self) -> Result<(), IpcError> {
        self.read_pos = 0;
        Ok(())
    }

    fn set_max_chunk(&mut self, max_chunk: u32) -> Result<(), IpcError> {
        self.max_chunk = max_chunk as usize;
        Ok(())
    }
}

fn serve_main() -> ! {
    let mut stream = MemStream::new();
    cos_std::object::serve(MEM_STREAM_INTERFACES, |cx, payload, reply| {
        dispatch_mem_stream(
            &mut stream,
            cx.badge,
            cx.schema,
            cx.method_id,
            payload,
            cx.recv_cap(),
            reply,
        )
    })
}

cos_std::object_entry!(serve_main);
