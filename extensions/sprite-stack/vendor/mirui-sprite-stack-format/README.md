# MIRX sprite-stack descriptor

The source and tests in `src/` come from `extensions/sprite-stack/format/src/` in [Mirui](https://github.com/W-Mai/mirui) at `f09a353d416942854bbcef6c4cef2e004dd61aef`. The local manifest uses ICU's registry version of `mirx` so the descriptor and the image reader share the same MIRX types.

For a source update, copy the complete upstream `src/` directory and MIT license, update the revision above and run `cargo test -p mirui-sprite-stack-format` and `cargo test -p icu_tool --bin icu sprite_stack`. Verify the copy with `diff -ru "$MIRUI/extensions/sprite-stack/format/src" extensions/sprite-stack/vendor/mirui-sprite-stack-format/src` from the ICU checkout.
