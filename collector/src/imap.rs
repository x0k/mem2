//! Minimal IMAP4rev1 client: LOGIN, SELECT, UID SEARCH, UID FETCH
//! `BODY.PEEK[]` (peek so imported mail stays unread in the mailbox).
//!
//! Only the read path the collector needs, over a buffered byte stream
//! with correct `{literal}` handling. State (UIDVALIDITY + last imported
//! UID) lives in the collector state file, so a poll never re-imports a
//! message and mailbox rebuilds (UIDVALIDITY change) restart cleanly.

use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use tokio::io::{
    AsyncBufReadExt as _, AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, BufReader,
};
use tokio::net::TcpStream;

enum StreamIo {
    Plain(TcpStream),
    Tls(Box<tokio_rustls::client::TlsStream<TcpStream>>),
}

impl AsyncRead for StreamIo {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        match self.get_mut() {
            StreamIo::Plain(s) => Pin::new(s).poll_read(cx, buf),
            StreamIo::Tls(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for StreamIo {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<io::Result<usize>> {
        match self.get_mut() {
            StreamIo::Plain(s) => Pin::new(s).poll_write(cx, buf),
            StreamIo::Tls(s) => Pin::new(s).poll_write(cx, buf),
        }
    }
    fn poll_flush(
        self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        match self.get_mut() {
            StreamIo::Plain(s) => Pin::new(s).poll_flush(cx),
            StreamIo::Tls(s) => Pin::new(s).poll_flush(cx),
        }
    }
    fn poll_shutdown(
        self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        match self.get_mut() {
            StreamIo::Plain(s) => Pin::new(s).poll_shutdown(cx),
            StreamIo::Tls(s) => Pin::new(s).poll_shutdown(cx),
        }
    }
}

pub struct ImapClient {
    reader: BufReader<StreamIo>,
    tag: u32,
}

/// One command's untagged lines plus any `{literal}` payloads, in order.
#[derive(Debug, Default)]
pub struct Response {
    pub lines: Vec<String>,
    pub literals: Vec<Vec<u8>>,
}

impl ImapClient {
    pub async fn connect(host: &str, port: u16, tls: bool) -> Result<ImapClient> {
        let addr = (host, port);
        let tcp = tokio::time::timeout(Duration::from_secs(30), TcpStream::connect(addr))
            .await
            .context("IMAP connect timed out")?
            .with_context(|| format!("connect to IMAP {host}:{port}"))?;
        let io = if tls {
            let config = rustls::ClientConfig::builder_with_provider(Arc::new(
                rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .context("IMAP TLS protocol versions")?
            .with_root_certificates(Arc::new(rustls::RootCertStore {
                roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
            }))
            .with_no_client_auth();
            let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
            let server_name = rustls::pki_types::ServerName::try_from(host.to_string())
                .with_context(|| format!("invalid IMAP host name {host:?}"))?;
            let stream =
                tokio::time::timeout(Duration::from_secs(30), connector.connect(server_name, tcp))
                    .await
                    .context("IMAP TLS handshake timed out")?
                    .with_context(|| format!("TLS handshake with IMAP {host}"))?;
            StreamIo::Tls(Box::new(stream))
        } else {
            StreamIo::Plain(tcp)
        };
        let mut client = ImapClient {
            reader: BufReader::new(io),
            tag: 0,
        };
        let mut line = Vec::new();
        client
            .reader
            .read_until(b'\n', &mut line)
            .await
            .context("read IMAP greeting")?;
        if line.is_empty() {
            bail!("IMAP server closed the connection without a greeting");
        }
        Ok(client)
    }

    pub async fn login(&mut self, username: &str, password: &str) -> Result<()> {
        let resp = self
            .command(&format!("LOGIN {} {}", quoted(username), quoted(password)))
            .await?;
        require_ok(&resp, "LOGIN")?;
        Ok(())
    }

    /// SELECT a mailbox; returns its UIDVALIDITY.
    pub async fn select(&mut self, mailbox: &str) -> Result<Option<u64>> {
        let resp = self.command(&format!("SELECT {}", quoted(mailbox))).await?;
        require_ok(&resp, "SELECT")?;
        Ok(resp.lines.iter().find_map(|l| parse_uidvalidity(l)))
    }

    /// All UIDs in the selected mailbox, ascending.
    pub async fn uid_search_all(&mut self) -> Result<Vec<u64>> {
        let resp = self.command("UID SEARCH ALL").await?;
        require_ok(&resp, "UID SEARCH")?;
        Ok(resp
            .lines
            .iter()
            .find_map(|l| parse_search_uids(l))
            .unwrap_or_default())
    }

    /// Fetch one message by UID (PEEK: does not set \Seen).
    pub async fn fetch(&mut self, uid: u64) -> Result<Vec<u8>> {
        let resp = self
            .command(&format!("UID FETCH {uid} (BODY.PEEK[])"))
            .await?;
        require_ok(&resp, "UID FETCH")?;
        resp.literals
            .into_iter()
            .next()
            .context("UID FETCH returned no message body")
    }

    pub async fn logout(&mut self) {
        let _ = self.command("LOGOUT").await;
    }

    async fn command(&mut self, cmd: &str) -> Result<Response> {
        self.tag += 1;
        let tag = format!("a{}", self.tag);
        let line = format!("{tag} {cmd}\r\n");
        // Writes go to the stream under the read buffer; the buffer only
        // holds bytes already read from the server, never unsent output.
        let inner = self.reader.get_mut();
        Pin::new(&mut *inner)
            .write_all(line.as_bytes())
            .await
            .context("send IMAP command")?;
        Pin::new(&mut *inner)
            .flush()
            .await
            .context("flush IMAP command")?;

        let mut resp = Response::default();
        let mut raw_line: Vec<u8> = Vec::new();
        loop {
            raw_line.clear();
            let n = self
                .reader
                .read_until(b'\n', &mut raw_line)
                .await
                .context("read IMAP response")?;
            if n == 0 {
                bail!("IMAP server closed the connection mid-command ({cmd})");
            }
            let text = String::from_utf8_lossy(&raw_line)
                .trim_end_matches(['\r', '\n'])
                .to_string();
            resp.lines.push(text.clone());
            if let Some(lit_len) = literal_len(&text) {
                let mut literal = vec![0u8; lit_len];
                self.reader
                    .read_exact(&mut literal)
                    .await
                    .context("read IMAP literal")?;
                resp.literals.push(literal);
                continue;
            }
            if text.starts_with(&format!("{tag} ")) {
                return Ok(resp);
            }
        }
    }
}

fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn require_ok(resp: &Response, what: &str) -> Result<()> {
    let last = resp.lines.last().map(|s| s.as_str()).unwrap_or("");
    if last.contains(" OK") || last.contains("\tOK") {
        Ok(())
    } else {
        bail!("IMAP {what} failed: {}", last.trim())
    }
}

/// `{123}` at the end of a FETCH response line announces a literal.
fn literal_len(line: &str) -> Option<usize> {
    let line = line.trim_end();
    if !line.ends_with('}') {
        return None;
    }
    let start = line.rfind('{')?;
    line[start + 1..line.len() - 1].parse().ok()
}

pub fn parse_uidvalidity(line: &str) -> Option<u64> {
    let marker = "[UIDVALIDITY ";
    let start = line.find(marker)? + marker.len();
    let rest = &line[start..];
    let end = rest.find(|c: char| !c.is_ascii_digit())?;
    rest[..end].parse().ok()
}

pub fn parse_search_uids(line: &str) -> Option<Vec<u64>> {
    let rest = line.strip_prefix("* SEARCH")?;
    Some(
        rest.split_whitespace()
            .filter_map(|w| w.parse::<u64>().ok())
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_untagged_responses() {
        assert_eq!(
            parse_uidvalidity("* OK [UIDVALIDITY 987654321] UIDs valid"),
            Some(987654321)
        );
        assert_eq!(parse_search_uids("* SEARCH 1 2 300"), Some(vec![1, 2, 300]));
        assert_eq!(parse_search_uids("* SEARCH"), Some(vec![]));
        assert_eq!(parse_search_uids("* 3 EXISTS"), None);
    }

    #[test]
    fn literal_lengths_are_detected() {
        assert_eq!(literal_len("* 1 FETCH (UID 9 BODY[] {123}"), Some(123));
        assert_eq!(literal_len("* OK done"), None);
        assert_eq!(literal_len("a1 OK [READ-WRITE] {not digits}"), None);
    }

    #[test]
    fn quoting_escapes() {
        assert_eq!(quoted(r#"a"b\c"#), r#""a\"b\\c""#);
    }
}
