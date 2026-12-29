use crate::error::{NovaError, NovaResult};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const CALLBACK_PATH: &str = "/callback";

pub fn parse_callback(line: &str, expected_state: &str) -> Option<NovaResult<String>> {
    let mut words = line.split_ascii_whitespace();
    if words.next()? != "GET" {
        return None;
    }
    let target = words.next()?;
    if !matches!(words.next()?, "HTTP/1.1" | "HTTP/1.0") || words.next().is_some() {
        return None;
    }
    let (path, query) = target.split_once('?')?;
    if path != CALLBACK_PATH {
        return None;
    }
    let (mut state, mut code, mut error) = (None, None, None);
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        let slot = match key.as_ref() {
            "state" => &mut state,
            "code" => &mut code,
            "error" => &mut error,
            _ => continue,
        };
        if slot.replace(value.into_owned()).is_some() {
            return None;
        }
    }
    if state.as_deref() != Some(expected_state) {
        return None;
    }
    match (code, error.as_deref()) {
        (Some(code), None) if !code.is_empty() => Some(Ok(code)),
        (None, Some("access_denied")) => Some(Err(NovaError::Cancelled)),
        _ => Some(Err(NovaError::AuthRequired(
            "Google did not grant authorization. Check the consent screen and try again.".into(),
        ))),
    }
}

async fn read_request_line(stream: &mut TcpStream) -> Option<String> {
    let mut request = Vec::with_capacity(1024);
    let mut chunk = [0; 1024];
    while request.len() < 8192 {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        request.extend_from_slice(&chunk[..n]);
        if let Some(end) = request.windows(2).position(|pair| pair == b"\r\n") {
            return String::from_utf8(request[..end].to_vec()).ok();
        }
    }
    None
}

pub async fn receive(listener: TcpListener, state: &str) -> NovaResult<String> {
    loop {
        let (mut stream, _) = listener.accept().await?;
        let result = tokio::time::timeout(Duration::from_secs(2), read_request_line(&mut stream))
            .await
            .ok()
            .flatten()
            .and_then(|line| parse_callback(&line, state));
        let (status, body) = match &result {
            Some(Ok(_)) => (
                "200 OK",
                "Authorization received. Return to Cloudora to check the connection.",
            ),
            Some(Err(_)) => (
                "400 Bad Request",
                "Authorization did not complete. Return to Cloudora.",
            ),
            None => ("400 Bad Request", "Invalid Cloudora callback."),
        };
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let _ = tokio::time::timeout(
            Duration::from_secs(1),
            stream.write_all(response.as_bytes()),
        )
        .await;
        if let Some(result) = result {
            return result;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rejects_unrelated_and_wrong_state_then_accepts_fragmented_callback() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(receive(listener, "expected"));
        for request in [
            "GET /favicon.ico?state=expected&code=x HTTP/1.1\r\n",
            "GET /callback?state=wrong&code=x HTTP/1.1\r\n",
            "GET /callback?state=expected&state=wrong&code=x HTTP/1.1\r\n",
        ] {
            let mut client = TcpStream::connect(addr).await.unwrap();
            client.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            client.read_to_string(&mut response).await.unwrap();
            assert!(response.starts_with("HTTP/1.1 400"));
        }
        let mut client = TcpStream::connect(addr).await.unwrap();
        client.write_all(b"GET /callback?state=ex").await.unwrap();
        client
            .write_all(b"pected&code=a%2Bb HTTP/1.1\r\n")
            .await
            .unwrap();
        assert_eq!(server.await.unwrap().unwrap(), "a+b");
    }

    #[test]
    fn consent_denial_is_cancellation() {
        assert!(matches!(
            parse_callback("GET /callback?state=s&error=access_denied HTTP/1.1", "s"),
            Some(Err(NovaError::Cancelled))
        ));
    }
}
