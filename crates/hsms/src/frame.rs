//! Framing: a 4-byte length, the 10-byte header, the body (SEMI E37 §8.1).

use std::fmt;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};

use crate::header::Header;

/// One HSMS message as it travels: header and raw body bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// The header.
    pub header: Header,
    /// The body: SECS-II bytes for a data message, empty for a control message.
    pub body: Vec<u8>,
}

impl Frame {
    /// A frame without a body.
    pub fn control(header: Header) -> Frame {
        Frame {
            header,
            body: Vec::new(),
        }
    }

    /// The message length field: header plus body.
    pub fn message_length(&self) -> usize {
        Header::LEN + self.body.len()
    }

    /// The frame as it goes on the wire.
    ///
    /// # Panics
    ///
    /// Never for a body that came from a SECS-II item; a body over `u32::MAX - 10` bytes
    /// cannot be framed and panics.
    pub fn to_bytes(&self) -> Vec<u8> {
        let length = u32::try_from(self.message_length()).expect("HSMS message length fits u32");
        let mut out = Vec::with_capacity(4 + self.message_length());
        out.extend_from_slice(&length.to_be_bytes());
        out.extend_from_slice(&self.header.to_bytes());
        out.extend_from_slice(&self.body);
        out
    }
}

/// Why a frame could not be read. Every one of these ends the connection (E37.1 Tables 1–2).
#[derive(Debug)]
pub enum FrameError {
    /// The socket failed.
    Io(std::io::Error),
    /// The peer closed the connection in the middle of a message.
    Truncated,
    /// More than T8 passed between bytes of one message.
    T8Timeout,
    /// The length field is below 10, the header size.
    TooShort(u32),
    /// The length field exceeds the configured maximum.
    TooLong {
        /// The length field.
        length: u32,
        /// The configured maximum.
        max: u32,
    },
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameError::Io(e) => write!(f, "TCP/IP error: {e}"),
            FrameError::Truncated => f.write_str("connection closed inside a message"),
            FrameError::T8Timeout => f.write_str("T8 inter-character timeout"),
            FrameError::TooShort(length) => {
                write!(
                    f,
                    "message length {length} is shorter than the 10-byte header"
                )
            }
            FrameError::TooLong { length, max } => {
                write!(f, "message length {length} exceeds the maximum of {max}")
            }
        }
    }
}

impl std::error::Error for FrameError {}

/// Reads one frame.
///
/// Returns `Ok(None)` when the peer closes the connection between messages. Waiting for
/// the first byte of a message has no limit (an idle link is normal); once it has arrived,
/// every further read must deliver within `t8`.
pub async fn read_frame<R: AsyncRead + Unpin>(
    reader: &mut R,
    max_length: u32,
    t8: Duration,
) -> Result<Option<Frame>, FrameError> {
    let mut length = [0u8; 4];
    let first = reader.read(&mut length).await.map_err(FrameError::Io)?;
    if first == 0 {
        return Ok(None);
    }
    read_rest(reader, &mut length, first, t8).await?;
    let length = u32::from_be_bytes(length);
    if length < Header::LEN as u32 {
        return Err(FrameError::TooShort(length));
    }
    if length > max_length {
        return Err(FrameError::TooLong {
            length,
            max: max_length,
        });
    }

    let mut header = [0u8; Header::LEN];
    read_rest(reader, &mut header, 0, t8).await?;
    // The length was checked against the maximum, so this allocation is bounded by it.
    let mut body = vec![0u8; length as usize - Header::LEN];
    read_rest(reader, &mut body, 0, t8).await?;
    Ok(Some(Frame {
        header: Header::from_bytes(header),
        body,
    }))
}

/// Fills `buf[filled..]`, each read bounded by T8.
async fn read_rest<R: AsyncRead + Unpin>(
    reader: &mut R,
    buf: &mut [u8],
    mut filled: usize,
    t8: Duration,
) -> Result<(), FrameError> {
    while filled < buf.len() {
        let n = tokio::time::timeout(t8, reader.read(&mut buf[filled..]))
            .await
            .map_err(|_| FrameError::T8Timeout)?
            .map_err(FrameError::Io)?;
        if n == 0 {
            return Err(FrameError::Truncated);
        }
        filled += n;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::header::SType;
    use tokio::io::AsyncWriteExt;

    const T8: Duration = Duration::from_millis(200);

    async fn read(bytes: &[u8]) -> Result<Option<Frame>, FrameError> {
        let mut reader = bytes;
        read_frame(&mut reader, 1024, T8).await
    }

    #[test]
    fn select_req_bytes() {
        let frame = Frame::control(Header::control(SType::SelectReq, 1));
        assert_eq!(
            frame.to_bytes(),
            [0, 0, 0, 10, 0xFF, 0xFF, 0, 0, 0, 1, 0, 0, 0, 1]
        );
    }

    #[test]
    fn data_frame_bytes() {
        // S1F1 W, device 0, system 0x10, no body.
        let frame = Frame::control(Header::data(0, 1, 1, true, 0x10));
        assert_eq!(
            frame.to_bytes(),
            [0, 0, 0, 10, 0, 0, 0x81, 1, 0, 0, 0, 0, 0, 0x10]
        );
        // S1F2 with <L [0]>.
        let frame = Frame {
            header: Header::data(0, 1, 2, false, 0x10),
            body: vec![0x01, 0x00],
        };
        assert_eq!(
            frame.to_bytes(),
            [0, 0, 0, 12, 0, 0, 0x01, 2, 0, 0, 0, 0, 0, 0x10, 0x01, 0x00]
        );
    }

    #[tokio::test]
    async fn round_trip() {
        let frame = Frame {
            header: Header::data(7, 6, 11, true, 99),
            body: vec![1, 2, 3],
        };
        let bytes = frame.to_bytes();
        assert_eq!(read(&bytes).await.unwrap(), Some(frame));
    }

    #[tokio::test]
    async fn two_frames_back_to_back() {
        let a = Frame::control(Header::control(SType::LinktestReq, 1));
        let b = Frame {
            header: Header::data(0, 1, 4, false, 2),
            body: vec![0x01, 0x00],
        };
        let mut bytes = a.to_bytes();
        bytes.extend(b.to_bytes());
        let mut reader = &bytes[..];
        assert_eq!(read_frame(&mut reader, 1024, T8).await.unwrap(), Some(a));
        assert_eq!(read_frame(&mut reader, 1024, T8).await.unwrap(), Some(b));
        assert_eq!(read_frame(&mut reader, 1024, T8).await.unwrap(), None);
    }

    #[tokio::test]
    async fn clean_eof_between_frames() {
        assert_eq!(read(&[]).await.unwrap(), None);
    }

    #[tokio::test]
    async fn eof_inside_a_frame() {
        assert!(matches!(read(&[0, 0]).await, Err(FrameError::Truncated)));
        assert!(matches!(
            read(&[0, 0, 0, 10, 0xFF]).await,
            Err(FrameError::Truncated)
        ));
        assert!(matches!(
            read(&[0, 0, 0, 12, 0xFF, 0xFF, 0, 0, 0, 1, 0, 0, 0, 1, 0x01]).await,
            Err(FrameError::Truncated)
        ));
    }

    #[tokio::test]
    async fn length_limits() {
        assert!(matches!(
            read(&[0, 0, 0, 9]).await,
            Err(FrameError::TooShort(9))
        ));
        assert!(matches!(
            read(&[0, 0, 0, 0]).await,
            Err(FrameError::TooShort(0))
        ));
        assert!(matches!(
            read(&[0, 0, 4, 1]).await,
            Err(FrameError::TooLong {
                length: 1025,
                max: 1024
            })
        ));
        // A claimed 4 GiB message is refused before anything is allocated.
        assert!(matches!(
            read(&[0xFF, 0xFF, 0xFF, 0xFF]).await,
            Err(FrameError::TooLong { .. })
        ));
    }

    #[tokio::test]
    async fn t8_fires_between_bytes_not_before_the_first() {
        let (mut client, mut server) = tokio::io::duplex(64);
        let reader = tokio::spawn(async move { read_frame(&mut server, 1024, T8).await });
        // Idle longer than T8 before the message starts: fine.
        tokio::time::sleep(T8 * 2).await;
        client.write_all(&[0, 0]).await.unwrap();
        // Then stall inside the length field.
        let result = reader.await.unwrap();
        assert!(matches!(result, Err(FrameError::T8Timeout)), "{result:?}");
        drop(client);
    }

    #[tokio::test]
    async fn slow_but_steady_bytes_are_fine() {
        let frame = Frame::control(Header::control(SType::LinktestReq, 3));
        let bytes = frame.to_bytes();
        let (mut client, mut server) = tokio::io::duplex(64);
        let reader = tokio::spawn(async move { read_frame(&mut server, 1024, T8).await });
        for b in bytes {
            client.write_all(&[b]).await.unwrap();
            tokio::time::sleep(T8 / 4).await;
        }
        assert_eq!(reader.await.unwrap().unwrap(), Some(frame));
    }
}
