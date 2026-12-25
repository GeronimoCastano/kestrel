# Outside services

Most apps use a few services that somebody else runs: an AI model, a place for files, email,
search, push messages. Each one takes ordinary HTTP requests with JSON, so `std.http` and `std.json` are all you
need. There is no package to install or to keep up to date.

[`examples/services`](https://github.com/GeronimoCastano/kestrel/tree/main/examples/services) is a
small server for notes that uses five of them. Each has a file of its own to copy into your
project. `tests/services_example.rs` runs the server against pretend services, without an account.

| File | Service | Others that work the same way |
|---|---|---|
| `ai.kes` | Claude, a model that answers questions | other models have their own names for the fields |
| `storage.kes` | Files in Amazon S3 | Cloudflare R2, Backblaze B2 and most others speak S3 too |
| `mail.kes` | Email through Resend | Postmark, Mailgun: other names for the fields |
| `push.kes` | Push messages through Apple and Google | none: only they reach a closed app |
| `search.kes` | Search through Meilisearch, on your own computer or theirs | Typesense, Algolia |

For payments and sign-in, read [Payments](payments.md) and [Sign-in](signin.md).

## Rules that the example keeps

- **Keys stay on the server.** Anyone can read a key inside an app. The app asks your server, and
  your server asks the service.
- **Know who asks.** The example lets everybody in, to stay short. In a real app, check the
  session first and limit how often one person can ask: each answer and each email costs money.
- **A visitor sees no details of a failure.** An Error goes to the server's log, and the visitor
  gets a plain 500.
- **Sending twice does no harm.** The email has an idempotency key, so a repeated request sends
  nothing new.

## Names with underscores

Many services write `max_tokens` where Kestrel writes `maxTokens`. Add `snakeCase = true`, and
`std.json` changes the names in both directions:

```kestrel
record Question(model : String, maxTokens : Int)

let text := json.encode(question, snakeCase = true)   // {"model":"...","max_tokens":1000}
let read : Question := json.decode(text, snakeCase = true)?
```

Add `ignoreUnknown = true` when you read a reply. Services add new fields without asking.

## An AI model

`ai.ask` sends the whole conversation and calls your function with each piece of the answer. The
server passes the pieces on as an event stream, so the words appear while the model writes:

```kestrel
return q.events(
    send => {
        let whole := ai.ask(services.ai, turns, text => send(http.Event(text)))?
        send(http.Event(if whole.complete then "" else "cut", name = "end"))?
    },
)
```

The app reads them with `http.events`. The last event is named `end`. When the stream stops
without it, something went wrong halfway, and the app can offer to try again.

- The key comes from the [Claude Console](https://platform.claude.com). Usage costs money per word
  read and written, so set a limit there.
- The service keeps requests to the model in the example for 30 days, for safety checks. Tell the
  people who use your app where their questions go. If the 30 days are a problem, read the
  service's rules for its other models and set `model`.
- When the model declines a question, `ask` returns an Error. The example first lets a second
  model try, because the check can be wrong.
- What a model writes is text from outside. Never run it, and never put it in a page as HTML.

To let the model use your app instead, read [`std.mcp`](std/mcp.md).

## Files

A large picture should not pass through your server. `storage.link` makes an address that lets one
person write or read one file for ten minutes. The app asks for it and sends the picture there:

```kestrel
let link := storage.link(bucket, name, now, method = "PUT")?   // on the server
http.request("PUT", link, picture)?                            // in the app
```

The server picks the file's name, so nobody can write over somebody else's file. Keep the bucket
closed to the public and hand out links. For small files that the server makes itself, there are
`storage.save`, `storage.load` and `storage.remove`.

The signature follows Amazon's rules, and the example's own test compares it with the one in
Amazon's documentation.

## Email

`mail.send` needs a domain that you own. The service shows which DNS records to add, so that
other mail servers trust your messages. Send from a background task when somebody waits for the
reply: a mail service can take a second.

## Push messages

A message for an app that is closed goes through Apple or Google. An app made with Kestrel UI gets its
address from [`kui.push`](https://geronimocastano.github.io/kestrel-ui/guides/notifications/) and
sends it to your server, which keeps it with the person:

```kestrel
let message := push.Message("Ana", "Dinner at eight?", link = "chat:12", key = "chat-12")
if !push.send(services.push, passes, address, message)? {
    // The app is gone from that device, so delete the address.
}
```

A tap opens the app with the `link`. A message with the same `key` as an older one takes its place.

The key from Apple and the service account from Google stay on the server. The server shows them a
pass instead, which lasts an hour. All tasks share the passes, because Apple refuses a server that
makes a new one with every message.

Messages can get lost, and Apple and Google can read them. Say that something is new, and let the app
read the rest from your server. Send them from a background task when somebody waits for the reply.

- Apple needs a paid developer account. Create a key for push notifications there, download its
  `.p8` file, and note the key's ID and your team's ID.
- Google needs a free Firebase project. Its console makes the file of a service account under Project
  settings, Service accounts.

## Search

PostgreSQL and SQLite can search text too, and that is enough for many apps. A search service adds
results while a person types and finds "kestrel" for "kestral". It holds a copy of your data: write
to the database first, then call `search.add`. If that fails, add the note again later.

## Run it

```sh
cd examples/services
export ANTHROPIC_API_KEY="..."
export BUCKET="https://NAME.s3.eu-central-1.amazonaws.com" BUCKET_REGION="eu-central-1"
export BUCKET_ID="..." BUCKET_SECRET="..."
export RESEND_KEY="..." MAIL_FROM="Notes <notes@your-domain.example>"
export SEARCH="http://127.0.0.1:7700" SEARCH_KEY="..."
export APPLE_KEY="AuthKey_ID.p8" APPLE_KEY_ID="..." APPLE_TEAM="..." APP_ID="org.example.notes"
export GOOGLE_ACCOUNT="service-account.json"
kestrel run main.kes
```

Leave the last two lines out if you send no push messages.

```sh
curl -N -d '[{"role":"user","content":"What does a kestrel eat?"}]' localhost:8080/ask
```

## Another service

Read its page about requests, then follow the shape of `mail.kes`: a record with the key and the
address, a record for each request and reply, and one function per job. Keep the address in a field
with a default. A test can then point it at a pretend service, as `tests/services_example.rs` does.
