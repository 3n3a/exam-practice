# exam-practice

A small local practice-exam player. One binary serves the web player and a folder of JSON question sets.

## Install

```sh
cargo install --git https://github.com/3n3a/exam-practice
```

Static Linux binaries (musl, no glibc), x86_64 and aarch64: `scripts/build-musl.sh`
(needs zig, `cargo-zigbuild` and the two `*-unknown-linux-musl` rustup targets).

Prebuilt binaries for Linux (x86_64, aarch64), macOS (Apple silicon) and Windows (x86_64) are on the
[releases page](https://github.com/3n3a/exam-practice/releases). Pushing a tag that matches the
version in `Cargo.toml`, such as `1.0.0`, builds and publishes them.

## Use

```sh
exam-practice sets --open                 # pick a set from ./sets, or upload one in the browser
exam-practice sets --no-upload            # server sets only
exam-practice --force exam.json --open    # exactly this set: no picker, no upload
exam-practice --force exam.json --results out.json --once --open --port 0
exam-practice validate exam.json          # check a set
exam-practice schema                      # print the JSON schema
```

The URL is printed on stdout. The default is `127.0.0.1:8787`; `--port 0` picks a free port.
There is no authentication, so think twice before `--host 0.0.0.0`.
Only `*.json` files of the served folder are reachable. Uploaded files never leave the browser.

## Question sets

See [`schema/questions.schema.json`](schema/questions.schema.json) and the example
[`sets/rust-basics.json`](sets/rust-basics.json). Questions and options can carry code; question,
option and explanation text understand `` `inline code` `` and fenced blocks. Options are shuffled,
so explanations should not refer to them by letter.

`validate` is stricter than the player's upload check: it also rejects unknown fields.

## Results

With `--results PATH` the player sends this when an exam is finished:

```json
{ "set": "exam.json", "exam": { "code": null, "title": "..." }, "mode": "practice",
  "timedOut": false, "startedAt": "...", "finishedAt": "...",
  "score": { "correct": 4, "total": 5, "percent": 80 },
  "items": [{ "id": "q1", "domain": "own", "correct": false,
              "answer": ["B"], "expected": ["A"], "flagged": false }] }
```

`answer` and `expected` are option ids from the file, not the shuffled letters on screen.
