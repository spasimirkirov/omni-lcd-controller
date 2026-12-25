# Local API

Programs on the same computer can show pictures, animations and live video on the
displays for a limited time. The profile of the user returns by itself.

The API is **off by default**. Turn it on in *Settings, Other programs* and create
a token for every program. Working examples are in [`examples/api`](../examples/api).

- Address: `http://127.0.0.1:47632/api/v1`. The port can be changed. Other
  computers cannot connect.
- Send the token with every request: `Authorization: Bearer <token>`.
- Answers are JSON. Errors look like `{"error": "in_use", "message": "..."}`.

## Taking a display

1. `POST /devices/{id}/override` answers with a **lease**.
2. Send content with the header `X-Omni-LCD-Lease: <lease>`, or open a stream.
3. `DELETE /devices/{id}/override` gives the display back.

A lease ends when it is given back or when its time runs out. Every picture and
every heartbeat starts the time again. After a lost stream there are 3 seconds to
reconnect.

**Conflicts.** One program holds a display at a time. Another one takes over only
with a higher priority; with an equal one it gets `409 in_use`. A program can ask
for a priority from 0 to 50; higher values count as 50. Whatever the user does with the
display in Omni LCD (apply, play, pause, stop) ends the lease at once.

## Requests

| Method and path | Purpose |
| --- | --- |
| `GET /health` | `{"status": "ok", "api": 1, "version": "..."}`, needs no token |
| `GET /devices` | The displays this program may use |
| `GET /devices/{id}` | One display |
| `POST /devices/{id}/override` | Take the display |
| `POST /devices/{id}/heartbeat` | Start the time of the lease again |
| `DELETE /devices/{id}/override` | Give it back |
| `POST /devices/{id}/image` | Show a PNG, JPEG or WebP picture (request body) |
| `POST /devices/{id}/media` | Play a GIF or WebP animation, or show a picture |
| `GET /devices/{id}/stream` | WebSocket for live pictures |

A display:

```json
{
  "id": "233c-...", "name": "Thermaltake 2.1\" round LCD", "kind": "cpu_cooler",
  "width": 480, "height": 480, "shape": "circle",
  "connected": true, "playing": true, "max_fps": 30, "controlled_by": null
}
```

`width` and `height` are as the viewer sees them. Send pictures upright; Omni LCD turns
them for displays that are mounted upside down or sideways. Pictures of another
size are scaled to fill the display.

Body of `override`, all fields optional:

```json
{ "source": "Score", "duration_ms": 30000, "priority": 50 }
```

`duration_ms` is limited to 1 to 600 seconds. `source` is shown to the user next to
the name they gave the program.

## Live pictures

Open the WebSocket and send this text message first, within 5 seconds:

```json
{ "api": 1, "token": "<token>", "lease": "<lease>" }
```

Omni LCD answers with `{"type": "ready", "width": 480, "height": 480, ...}`. After
that, every **binary message is one complete JPEG** (PNG and WebP work too).

- Pictures are never queued. If they come faster than the display can show them,
  the newest one wins. Skip a picture while the last one is still being sent
  (`bufferedAmount > 0` in JavaScript).
- The limit is the FPS setting of the display. The round display reaches 20 to 34
  FPS, depending on how detailed the pictures are.
- Browsers slow down hidden pages. `examples/api/omni-lcd.js` encodes the pictures in a
  worker, which keeps 30 FPS while the page is in the background.
- `{"type": "error", ...}` reports a picture that cannot be read. After 10 in a row
  the stream ends.
- `{"type": "ended", "error": "lease_ended", ...}` is the last message when the
  display was taken back.

## Web pages

Pages in a browser are refused unless the user entered their address, for example
`http://localhost:5173`, when creating the token. The token then only works for
that page and for programs that are not browsers.

## Limits

| | |
| --- | --- |
| Requests | 20 per second and program, bursts of 40 |
| Streams | 4 at once |
| Live picture | 2 MB, up to 4096 pixels per side |
| `/image` and `/media` | 32 MB |

All pictures are decoded and encoded again, so damaged data never reaches the
hardware. Programs cannot read files, change settings, open addresses or send USB
commands. Omni LCD stores only a hash of each token. *Remove access* ends a program's
control immediately.
