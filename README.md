# blood-token

Solana's token `Transfer` instruction, written in [Blood](https://blood-lang.org).

| Compute units | SPL Token 3.5.0 | p-token (mainnet) | Blood |
|---|---:|---:|---:|
| Ordinary transfer | 4645 | 76 | **75** |
| By a delegate | 4752 | 81 | 81 |
| Wrapped SOL | 4736 | 83 | 86 |
| Signed by an account with data, such as a vault | 4645 | 76 | 122 |
| 2-of-3 multisig | 5869 | 349 | 616 |

Blood ties p-token on ordinary transfers and is slower on the rest. Most of the gain over SPL Token
comes from reading accounts in place, which p-token does too. p-token is also a complete token
program; this is one instruction.

**This is an unaudited demo in a pre-alpha language. Don't use it for real tokens.**

[Watch the demo](demo/demo.mp4)

## How it works

Blood has no Solana target. [`sbf/build.py`](sbf/build.py) takes the LLVM IR it emits for 64-bit
Linux, removes Blood's host runtime, and compiles the rest with Solana's LLVM. The transfer rules are
in [`transfer.blood`](transfer.blood), and all raw memory access is in [`input.blood`](input.blood).

## Build and test

Needs Blood 0.0.19, LLVM 22, Solana platform-tools v1.57 and Rust. The build looks for LLVM where
Homebrew puts it; set `LLVM_BIN` if yours is elsewhere.

```sh
python3 sbf/build.py
cd tests
cargo test                         # CASES=2000000 for a longer run
cargo run --example bench          # the table above, and more
```

The tests run random transfers, some with corrupted accounts, through all three programs. Results and
balances must match p-token. The only exceptions are states no real account can reach, which Blood
refuses: an overflowing balance, wrapped SOL without the SOL to back it, and a multisig listing more
than 11 signers.

## Demo

Needs [Bun](https://bun.sh) and [Surfpool](https://github.com/txtx/surfpool). It forks mainnet
locally, replaces the token program at its real address, then moves USDC and tries to steal some.

```sh
cd demo
bun install
bun demo.ts
```

## License

[MIT](LICENSE). The programs in `reference/` come from
[solana-program/token](https://github.com/solana-program/token) under
[Apache 2.0](reference/LICENSE): p-token v1.0.0, which is byte-identical to mainnet's on 2026-12-23,
and SPL Token 3.5.0.
