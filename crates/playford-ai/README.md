# playford-ai

The AI features of [Playford](https://github.com/TekGadgt/playford): provider adapters (Anthropic and OpenAI-compatible APIs), budgeted and logged calls that check and repair a model's answer, and features that analyze harmony, harmonize a melody, suggest continuations and compose. A model's answer is never applied directly: it becomes ordinary Playford commands, which are validated like any others and shown as a preview first.

Keys come from the system keychain or environment variables. Nothing here calls a model unless you run a feature with a provider. The `mock` module has scripted and replaying providers for tests.

```rust
for feature in playford_ai::feature::registry() {
    let info = feature.info();
    println!("{}: {}", info.id, info.title);
}
```

Most people use these features through the [`playford`](https://crates.io/crates/playford) command-line tool (`playford ai`) or its MCP server.

The library API is unstable at 0.1: expect breaking changes between minor versions until 1.0.

Part of [Playford](https://github.com/TekGadgt/playford). Licensed under MIT or Apache-2.0, at your option.
