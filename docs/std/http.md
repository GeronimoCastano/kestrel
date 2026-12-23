# std.http

HTTP and HTTPS requests. Each call returns the status, body and headers of the
reply, or an Error when no usable reply arrives. libcurl does the transfer on
macOS and Linux. WinHTTP does it on Windows. The library loads on the first
request, so a program that never imports `std.http` never loads it.

```kestrel
import std.http

let reply := http.get("https://example.org/data.json")?
print(reply.status)
print(reply.body)
print(http.header(reply, "content-type") ?? "unknown")
```

## Response

```kestrel
public record Response(status : Int, body : String, headers : String)
```

`status` is the HTTP status code. `body` is the reply body, which must be UTF-8
text. `headers` holds every response header, one `Name: value` line each, joined
by LF. Read a single header with `header`.

A 404 or a 500 is a normal `Response`. The program decides what to do with it.

## Functions

### `get(url, headers, timeoutMs, maxBytes)`

Sends a GET request.

```kestrel
get(url : String, headers : Map[String, String] = Map(), timeoutMs : Int = 30000, maxBytes : Int = 67108864) : Response or Error with Effects
```

| Argument | Meaning |
|---|---|
| `url` | An `http://` or `https://` address. |
| `headers` | Request headers, as a `Map` from name to value. Default: none. |
| `timeoutMs` | Milliseconds for the whole request, redirects included. Default: 30000. |
| `maxBytes` | The largest body the reply may carry. Default: 64 MiB (67108864 bytes). |

```kestrel
let reply := http.get("https://example.org/", headers = Map("Accept" => "text/html"))?
print(reply.status)
```

### `getBytes(url, headers, timeoutMs, maxBytes)`

Sends a GET request whose reply can be any data, such as an image or an archive. It
takes the arguments of `get` and returns `BytesResponse or Error`.

```kestrel
public record BytesResponse(status : Int, body : Bytes, headers : String)
```

```kestrel
import std.fs

let picture := http.getBytes("https://example.org/logo.png")?
if picture.status == 200 {
    fs.writeBytes("logo.png", picture.body)?
}
```

### `post(url, body, contentType, headers, timeoutMs, maxBytes)`

Sends a POST request. The body goes out as UTF-8 text, and `contentType` becomes
its Content-Type. The default is `application/json`. An empty `contentType` sends
no Content-Type header. A `headers` map that also names Content-Type is an Error.

```kestrel
let reply := http.post("https://example.org/api/items", "{\"name\":\"lamp\"}")?
print(reply.status)
```

### `request(method, url, body, headers, timeoutMs, maxBytes)`

Sends a request with any method, such as `PUT`, `DELETE` or `HEAD`. The method is
a token: letters, digits and the punctuation RFC 9110 allows in method names. A
`HEAD` reply has an empty body.

```kestrel
let reply := http.request("DELETE", "https://example.org/items/7")?
print(reply.status)
```

### `header(reply, name) : Option[String]`

Returns the value of the first header named `name`. The name matches without
regard to case, and the value loses its surrounding blanks. Returns `None` when
the reply has no such header. Use `reply.headers` to read every line, such as a
`Set-Cookie` that appears more than once.

```kestrel
print(http.header(reply, "Content-Type") ?? "no type")
```

## Errors

An Error means that the program has no usable reply. The usual causes are:

- The URL does not start with `http://` or `https://`.
- The method is not a token, or `timeoutMs` or `maxBytes` is out of range.
- A header name is not a token, or a header value holds a line break or a control character.
- The same header name appears twice, without regard to case.
- The host does not resolve, the connection is refused, or the TLS check fails.
- The request times out, or its task is cancelled.
- The body is larger than `maxBytes`, or it is not UTF-8 text.
- A redirect loops past 10 hops, points at an address that is not http or https,
  or goes from https to http.

Errors about a transfer name the host. No message shows a header value, or the
user name and password in a URL.

## Redirects

The transfer follows at most 10 redirects. Every hop uses the same headers, except
for those that carry credentials, described below.

- 301 and 302 turn a POST into a GET and drop its body.
- 303 turns any request into a GET and drops its body.
- 307 and 308 keep the method and the body.
- Authorization, Proxy-Authorization and Cookie stop at the first redirect that
  changes the host or port, and they stay withheld for the rest of the redirects.
  Any other header, such as an API key in a header of its own, goes to every hop.
- A redirect from `https://` to `http://` is refused.

## Limits and security

- TLS checks the server certificate and the host name on every HTTPS request.
  No option turns that check off.
- `maxBytes` applies to the body. A `Content-Length` above the limit stops the
  transfer before the body is read. Other bodies stop when they pass the limit.
- `timeoutMs` covers the whole request, including every redirect.
- The client sends no `Accept-Encoding` header and does not decode compressed
  replies. `get` returns an Error for a compressed body, because it is not text, and
  `getBytes` returns the compressed data.
- There is no cookie jar. Client certificates and streamed bodies are not
  supported.
- A response header value that is not UTF-8 is read as Latin-1. On Windows the
  system replaces the bytes that are not UTF-8 with `U+FFFD` first.

## Concurrency

Start several requests with `async` and collect them in a `scope`:

```kestrel
scope {
    let first := async http.get("https://example.org/a")
    let second := async http.get("https://example.org/b")
    print((await first)?.status)
    print((await second)?.status)
}?
```

`cancel` stops a request, and the awaited result is an Error. On macOS and Linux,
a cancel stops a transfer that is still receiving data soon after the cancel. On
Windows, a cancel takes effect between chunks of the body, so a request that is
still waiting for its reply ends when the reply starts or the time runs out.

## Platform notes

On macOS and Linux, the first request loads libcurl. If libcurl is missing, the
Error says why. Install it with the system package manager or Homebrew. On
Windows, the transfer uses WinHTTP, which ships with the operating system.
