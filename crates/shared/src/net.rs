//! Transport setup shared by the server and every kind of client (the Bevy
//! game, test clients, and later load-test bots).

use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use renet::{ChannelConfig, ConnectionConfig, RenetClient, SendType};
use renet_netcode::{
    ClientAuthentication, ConnectToken, NetcodeClientTransport, NetcodeTransportError,
};

use crate::protocol::{Channel, ClientMsg, ServerMsg, decode, encode};

/// Channel layout. The same ids are used in both directions.
pub fn connection_config() -> ConnectionConfig {
    let channels = vec![
        ChannelConfig {
            channel_id: Channel::Reliable.into(),
            max_memory_usage_bytes: 5 * 1024 * 1024,
            send_type: SendType::ReliableOrdered {
                resend_time: Duration::from_millis(200),
            },
        },
        ChannelConfig {
            channel_id: Channel::Snapshot.into(),
            max_memory_usage_bytes: 5 * 1024 * 1024,
            send_type: SendType::Unreliable,
        },
    ];
    ConnectionConfig {
        available_bytes_per_tick: 60_000,
        server_channels_config: channels.clone(),
        client_channels_config: channels,
    }
}

/// Wall-clock time since the Unix epoch, as netcode expects.
pub fn now_since_epoch() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

#[derive(Debug)]
pub enum NetError {
    Io(io::Error),
    Transport(NetcodeTransportError),
}

impl std::fmt::Display for NetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NetError::Io(e) => write!(f, "network error: {e}"),
            NetError::Transport(e) => write!(f, "connection error: {e}"),
        }
    }
}

impl std::error::Error for NetError {}

impl From<io::Error> for NetError {
    fn from(e: io::Error) -> Self {
        NetError::Io(e)
    }
}

impl From<NetcodeTransportError> for NetError {
    fn from(e: NetcodeTransportError) -> Self {
        NetError::Transport(e)
    }
}

impl From<renet_netcode::NetcodeError> for NetError {
    fn from(e: renet_netcode::NetcodeError) -> Self {
        NetError::Transport(e.into())
    }
}

/// A connection to the game server.
///
/// Call [`NetClient::update`] once per frame, then read messages with
/// [`NetClient::receive`], queue your own with [`NetClient::send`], and finish
/// the frame with [`NetClient::flush`].
pub struct NetClient {
    client: RenetClient,
    transport: NetcodeClientTransport,
}

impl NetClient {
    /// Opens the game connection with a token from [`crate::login::login`].
    /// The token says which server address to use and carries the keys that
    /// encrypt the connection.
    pub fn connect(token: ConnectToken) -> Result<Self, NetError> {
        let server = token.server_addresses[0].ok_or_else(|| {
            NetError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                "login token has no server address",
            ))
        })?;
        let bind: SocketAddr = if server.is_ipv4() {
            "0.0.0.0:0".parse().expect("valid address")
        } else {
            "[::]:0".parse().expect("valid address")
        };
        let socket = UdpSocket::bind(bind)?;
        let transport = NetcodeClientTransport::new(
            now_since_epoch(),
            ClientAuthentication::Secure {
                connect_token: token,
            },
            socket,
        )?;
        Ok(Self {
            client: RenetClient::new(connection_config()),
            transport,
        })
    }

    /// Advances timers and receives packets. Returns an error once the
    /// connection is lost.
    pub fn update(&mut self, dt: Duration) -> Result<(), NetError> {
        self.client.update(dt);
        self.transport.update(dt, &mut self.client)?;
        Ok(())
    }

    pub fn is_connected(&self) -> bool {
        self.client.is_connected()
    }

    pub fn is_disconnected(&self) -> bool {
        self.client.is_disconnected()
    }

    /// Why the connection ended, in words, if it has.
    pub fn disconnect_reason(&self) -> Option<String> {
        self.client
            .disconnect_reason()
            .map(|r| r.to_string())
            .or_else(|| self.transport.disconnect_reason().map(|r| r.to_string()))
    }

    pub fn send(&mut self, msg: &ClientMsg) {
        self.client.send_message(Channel::Reliable, encode(msg));
    }

    /// Drains every message received so far. Reliable messages come first.
    /// Messages that fail to decode are logged and skipped.
    pub fn receive(&mut self) -> Vec<ServerMsg> {
        let mut out = Vec::new();
        for channel in [Channel::Reliable, Channel::Snapshot] {
            while let Some(bytes) = self.client.receive_message(channel) {
                match decode::<ServerMsg>(&bytes) {
                    Ok(msg) => out.push(msg),
                    Err(e) => log::warn!("dropping undecodable server message: {e}"),
                }
            }
        }
        out
    }

    /// Sends queued packets. Call at the end of every frame.
    pub fn flush(&mut self) -> Result<(), NetError> {
        self.transport.send_packets(&mut self.client)?;
        Ok(())
    }

    pub fn disconnect(&mut self) {
        self.transport.disconnect();
    }

    pub fn rtt_ms(&self) -> f64 {
        self.client.rtt() * 1000.0
    }
}
