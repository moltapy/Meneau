# `meneau-editor`

**0.4.0** · Rust 1.92+

Keep document content and history in the application. ControlledEditor gives each view a separate selection and validates edits against document revisions.

## Usage

```toml
[dependencies]
meneau-editor = "0.4.0"
```

```rust
fn main() {
    use meneau_editor::{DocumentId, TextBuffer};
    let doc = TextBuffer::new(DocumentId(1), "Hello".into());
    assert_eq!(doc.text(), "Hello");
}
```

[API reference](https://docs.rs/meneau-editor/0.4.0/) · [Migration from 0.3](https://github.com/moltapy/Meneau/blob/v0.4.0/docs/implementation/0.4.0-migration.en.md)

Licensed under MIT or Apache-2.0 at your option.
