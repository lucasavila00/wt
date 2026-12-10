use anyhow::{bail, Context, Result};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;

const MAX_HEADER: usize = 128 * 1024 * 1024;

pub trait DuplexStream: Read + Write + Send + 'static {
    fn try_clone_stream(&self) -> std::io::Result<Self>
    where
        Self: Sized;
    fn shutdown_stream(&self, how: Shutdown) -> std::io::Result<()>;
}

impl DuplexStream for UnixStream {
    fn try_clone_stream(&self) -> std::io::Result<Self> {
        self.try_clone()
    }

    fn shutdown_stream(&self, how: Shutdown) -> std::io::Result<()> {
        self.shutdown(how)
    }
}

pub fn read_json_line<T: DeserializeOwned>(stream: &mut impl Read) -> Result<T> {
    let mut line = Vec::new();
    while line.len() < MAX_HEADER {
        let mut byte = [0];
        stream
            .read_exact(&mut byte)
            .context("read request header")?;
        line.push(byte[0]);
        if byte[0] == b'\n' {
            return serde_json::from_slice(&line).context("decode request header");
        }
    }
    bail!("request header exceeds {MAX_HEADER} bytes")
}

pub fn write_json_line<T: Serialize>(stream: &mut impl Write, value: &T) -> Result<()> {
    serde_json::to_writer(&mut *stream, value).context("encode response header")?;
    stream.write_all(b"\n").context("write response header")?;
    stream.flush().context("flush response header")
}
