#![cfg_attr(not(test), no_std)]
#![cfg_attr(not(test), no_main)]

//! Streaming ASCII case-conversion filter built on `cos-std`.
//!
//! Reads arbitrary bytes (including embedded zeroes and inputs larger than its
//! 4 KiB stack buffer) from `cx.stdin` and writes transformed bytes to
//! `cx.stdout`, honoring `--lower` and an optional `PREFIX` environment value.

use cos_std::{
    Context, ExitStatus,
    io::{self, Write},
};

#[cos_std::main]
fn main(cx: &mut Context<'_>) -> io::Result<ExitStatus> {
    let mut lowercase = false;
    for arg in cx.args() {
        match arg {
            b"--lower" => lowercase = true,
            _ => {
                let _ = writeln!(cx.stderr, "usage: upper [--lower]");
                return Ok(ExitStatus(2));
            }
        }
    }

    let prefix = cx.var(b"PREFIX").filter(|p| !p.is_empty());
    let mut buf = [0u8; 4096];
    let mut at_line_start = true;

    loop {
        let n = cx.stdin.read(&mut buf)?;
        if n == 0 {
            return Ok(ExitStatus::SUCCESS);
        }
        let chunk = &mut buf[..n];
        if lowercase {
            chunk.make_ascii_lowercase();
        } else {
            chunk.make_ascii_uppercase();
        }

        if let Some(p) = prefix {
            write_prefixed(cx.stdout, chunk, p, &mut at_line_start)?;
        } else {
            cx.stdout.write_all(chunk)?;
        }
    }
}

fn write_prefixed(
    out: &mut dyn Write,
    chunk: &[u8],
    prefix: &[u8],
    at_line_start: &mut bool,
) -> io::Result<()> {
    let mut rest = chunk;
    while !rest.is_empty() {
        if *at_line_start {
            out.write_all(prefix)?;
            *at_line_start = false;
        }
        if let Some(nl) = rest.iter().position(|&b| b == b'\n') {
            out.write_all(&rest[..=nl])?;
            rest = &rest[nl + 1..];
            *at_line_start = true;
        } else {
            out.write_all(rest)?;
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cos_std::env::{LaunchRecord, encode_launch_record};
    use cos_std::io::{Empty, SliceReader, SliceWriter};
    use cos_std::process::run_with_context;

    #[test]
    fn one_byte_reads_short_writes_and_embedded_zeroes() {
        let mut stdin = SliceReader::with_max_chunk(b"ab\0cd\nEf!", 1);
        let mut out_buf = [0u8; 32];
        let mut stdout = SliceWriter::with_max_chunk(&mut out_buf, 2);
        let mut err_buf = [0u8; 64];
        let mut stderr = SliceWriter::new(&mut err_buf);

        let mut cx = Context::new(&mut stdin, &mut stdout, &mut stderr);
        let status = run_with_context(&mut cx, main);
        assert_eq!(status, ExitStatus::SUCCESS);
        assert_eq!(stdout.written(), b"AB\0CD\nEF!");
        assert!(stderr.written().is_empty());
    }

    #[test]
    fn input_larger_than_4kib_streams_without_allocation() {
        let mut input = [0u8; 10_000];
        for (i, b) in input.iter_mut().enumerate() {
            *b = b'a' + (i % 26) as u8;
        }
        let mut stdin = SliceReader::with_max_chunk(&input, 333);
        let mut out_buf = [0u8; 10_000];
        let mut stdout = SliceWriter::with_max_chunk(&mut out_buf, 500);
        let mut err_buf = [0u8; 64];
        let mut stderr = SliceWriter::new(&mut err_buf);

        let mut cx = Context::new(&mut stdin, &mut stdout, &mut stderr);
        assert_eq!(run_with_context(&mut cx, main), ExitStatus::SUCCESS);
        assert_eq!(stdout.written().len(), input.len());
        for (i, &b) in stdout.written().iter().enumerate() {
            assert_eq!(b, b'A' + (i % 26) as u8);
        }
        assert!(stderr.written().is_empty());
    }

    #[test]
    fn lower_flag_and_prefix_env_across_short_chunks() {
        let mut raw = [0u8; 128];
        let len = encode_launch_record(&[b"--lower"], &[(b"PREFIX", b"> ")], &mut raw).unwrap();
        let launch = LaunchRecord::parse(&raw[..len]).unwrap();

        let mut stdin = SliceReader::with_max_chunk(b"First Line\nSECOND\nThird", 3);
        let mut out_buf = [0u8; 128];
        let mut stdout = SliceWriter::with_max_chunk(&mut out_buf, 4);
        let mut err_buf = [0u8; 64];
        let mut stderr = SliceWriter::new(&mut err_buf);

        let mut cx = Context::with_launch(&mut stdin, &mut stdout, &mut stderr, launch);
        assert_eq!(run_with_context(&mut cx, main), ExitStatus::SUCCESS);
        assert_eq!(stdout.written(), b"> first line\n> second\n> third");
        assert!(stderr.written().is_empty());
    }

    #[test]
    fn unknown_arg_exits_with_code_2_and_diagnostic() {
        let mut raw = [0u8; 128];
        let len = encode_launch_record(&[b"--bogus"], &[], &mut raw).unwrap();
        let launch = LaunchRecord::parse(&raw[..len]).unwrap();

        let mut stdin = SliceReader::new(b"ignored");
        let mut out_buf = [0u8; 32];
        let mut stdout = SliceWriter::new(&mut out_buf);
        let mut err_buf = [0u8; 64];
        let mut stderr = SliceWriter::new(&mut err_buf);

        let mut cx = Context::with_launch(&mut stdin, &mut stdout, &mut stderr, launch);
        assert_eq!(run_with_context(&mut cx, main), ExitStatus(2));
        assert!(stdout.written().is_empty());
        assert_eq!(stderr.written(), b"usage: upper [--lower]\n");
    }

    #[test]
    fn write_zero_and_revoked_sink_report_failure_and_diagnostics() {
        // Exhausted destination triggers WriteZero -> exit status 1 + stderr.
        let mut stdin = SliceReader::new(b"abcdef");
        let mut tiny = [0u8; 2];
        let mut stdout = SliceWriter::new(&mut tiny);
        let mut err_buf = [0u8; 128];
        let mut stderr = SliceWriter::new(&mut err_buf);
        let mut cx = Context::new(&mut stdin, &mut stdout, &mut stderr);
        assert_eq!(run_with_context(&mut cx, main), ExitStatus::FAILURE);
        assert!(core::str::from_utf8(stderr.written()).unwrap().contains("zero bytes"));

        // Revoked sink reports BrokenPipe -> exit status 1 + stderr.
        struct RevokedSink;
        impl Write for RevokedSink {
            fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
                Err(io::Error::from_ipc(cos_std::IpcError::Revoked))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut stdin = SliceReader::new(b"hello");
        let mut stdout = RevokedSink;
        let mut err_buf = [0u8; 128];
        let mut stderr = SliceWriter::new(&mut err_buf);
        let mut cx = Context::new(&mut stdin, &mut stdout, &mut stderr);
        assert_eq!(run_with_context(&mut cx, main), ExitStatus::FAILURE);
        assert!(core::str::from_utf8(stderr.written()).unwrap().contains("revoked"));

        // Empty stdin produces empty output and status 0.
        let mut stdin = Empty;
        let mut out_buf = [0u8; 16];
        let mut stdout = SliceWriter::new(&mut out_buf);
        let mut err_buf = [0u8; 64];
        let mut stderr = SliceWriter::new(&mut err_buf);
        let mut cx = Context::new(&mut stdin, &mut stdout, &mut stderr);
        assert_eq!(run_with_context(&mut cx, main), ExitStatus::SUCCESS);
        assert!(stdout.written().is_empty());
        assert!(stderr.written().is_empty());
    }
}
