//! The guest's end of a channel, as a program in a guest uses it: connects to the host
//! socket granted at `127.0.0.1:PORT`, sends back every message it receives, and ends when the host
//! ends. The real-machine test of the channel runs it in a guest, built for Linux:
//!
//! cargo build --release --example echo -p poet-sandbox-channel --target aarch64-unknown-linux-musl
//!
//! Usage: echo PORT

use std::process::ExitCode;

use poet_sandbox_channel::Channel;

fn main() -> ExitCode {
    let Some(port) = std::env::args()
        .nth(1)
        .and_then(|port| port.parse::<u16>().ok())
    else {
        eprintln!("echo: usage: echo PORT");
        return ExitCode::from(2);
    };
    match echo(port) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("echo: {error} ({})", error.code());
            ExitCode::from(1)
        }
    }
}

fn echo(port: u16) -> Result<(), poet_sandbox_channel::ChannelError> {
    let mut channel = Channel::connect(("127.0.0.1", port))?;
    while let Some(message) = channel.receive()? {
        channel.send(&message)?;
    }
    channel.end()
}
