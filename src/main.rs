use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

//--------------------------------------- ROUTING

fn route(request_line: &str) -> (&'static str, &'static str) {
    if request_line.starts_with("GET /health ") {
        ("200 OK", r#"{"status":"Healthy"}"#)
    } else {
        ("404 Not Found", r#"{"error":"not found"}"#)
    }
}

//--------------------------------------- MAIN

fn main() {
    let listener = TcpListener::bind("0.0.0.0:8080").expect("could not bind port 8080");

    for mut stream in listener.incoming().flatten() {
        let mut request_line = String::new();
        if BufReader::new(&stream)
            .read_line(&mut request_line)
            .is_err()
        {
            continue;
        }

        let (status, body) = route(&request_line);
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes());
    }
}

//--------------------------------------- TESTS

#[cfg(test)]
mod tests {
    use super::route;

    #[test]
    fn health_returns_ok() {
        assert_eq!(route("GET /health HTTP/1.1\r\n").0, "200 OK");
    }

    #[test]
    fn unknown_path_returns_404() {
        assert_eq!(route("GET /nope HTTP/1.1\r\n").0, "404 Not Found");
    }
}
