//! No private socket for this system yet, so the bridge cannot be turned on. No connection can exist.
use crate::Result;
use embedded_lab::platform::linux_only;
use std::{
    ffi::OsStr,
    io::{self, Read, Write},
    net::Shutdown,
    path::Path,
    time::Duration,
};

const BRIDGE: &str = "The MCP bridge";

pub enum Stream {}

impl Stream {
    pub fn try_clone(&self) -> io::Result<Self> {
        match *self {}
    }
    pub fn shutdown(&self, _: Shutdown) -> io::Result<()> {
        match *self {}
    }
    pub fn set_read_timeout(&self, _: Option<Duration>) -> io::Result<()> {
        match *self {}
    }
    pub fn set_write_timeout(&self, _: Option<Duration>) -> io::Result<()> {
        match *self {}
    }
}

impl Read for Stream {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        match *self {}
    }
}

impl Write for Stream {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        match *self {}
    }
    fn flush(&mut self) -> io::Result<()> {
        match *self {}
    }
}

pub enum Socket {}

impl Socket {
    pub fn listen(_: Option<&OsStr>) -> Result<Self> {
        linux_only(BRIDGE)?;
        Err("The MCP bridge is unavailable".into())
    }
    pub fn path(&self) -> &Path {
        match *self {}
    }
    pub fn accept(&self) -> io::Result<Stream> {
        match *self {}
    }
    pub fn close(&self) {
        match *self {}
    }
}

pub fn connect(_: Option<&OsStr>) -> std::result::Result<Stream, String> {
    linux_only(BRIDGE)?;
    Err("The MCP bridge is unavailable".into())
}
