# draiw

Draw SVG images from a text prompt. `draiw` launches [goose](https://github.com/aaif-goose/goose)
as an [ACP](https://agentclientprotocol.com/) agent (`goose acp`, newline-delimited JSON-RPC over stdio),
asks the configured LLM for an SVG, validates it, and saves it to the given path.

## Requirements

- Rust (edition 2024)
- The `goose` CLI installed and configured with a model provider

## Usage

```bash
cargo run --release -- <PATH> <PROMPT> [--goose-command goose] [--timeout-secs 900]

cargo run --release -- out/fox.svg "a red fox sitting in a snowy forest"
```

Set `RUST_LOG=debug` to see the raw ACP messages.

## How it works

1. `PromptBuilder` wraps the user prompt with SVG-only instructions.
2. `GooseProcess` spawns `goose acp`; `AcpClient` runs `initialize`, `session/new` and `session/prompt`,
   collecting the streamed `agent_message_chunk` text. Permission requests are denied because drawing needs no tools.
3. `SvgExtractor` extracts the `<svg>` document and checks it is well-formed XML.
4. `SvgGenerator` writes the file, creating parent directories when needed.

## Tests

```bash
cargo test
```
