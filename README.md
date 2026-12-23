# blood-token

Solana's token transfer, written in [Blood](https://blood-lang.org).

| Transfer | SPL Token 3.5.0 | p-token (mainnet) | Blood |
|---|---:|---:|---:|
| Ordinary transfer | 4645 | 76 | **75** |
| Wrapped SOL | 4736 | 83 | 86 |
| By a delegate | 4752 | 81 | 81 |
| Authority with 80 bytes of data | 4645 | 76 | 122 |
| With an unused extra account | 4826 | 143 | 289 |
| To the same account | 4375 | 125 | 283 |
| 2-of-3 multisig | 5869 | 349 | 616 |
| 2-of-3 multisig, 60 extra accounts | 25969 | 3689 | 4996 |

Compute units, lower is better. All three programs get identical input in the same VM.

> **A demo. Don't use it for real tokens.** It is unaudited, and Blood is pre-alpha with known gaps
> in its safety checks.

## Reading the numbers

- **Most of the gain over SPL Token is design, not language.** Both p-token (Rust) and this program
  read accounts in place instead of unpacking them.
- **This program does less than p-token.** It has only `Transfer`; p-token is the whole token
  program. Treat 75 against 76 as a tie.
- **It only ties for a transfer signed by a plain wallet.** Other layouts, such as a program's vault as
  the authority, take a more general path that is slower than p-token's.
- **It checks for balance overflow**, as SPL Token does. p-token skips that check, which is safe for
  any real mint because the supply fits in 64 bits.

## How it works

Blood can't target Solana, so [`sbf/build.py`](sbf/build.py) takes the LLVM IR that Blood emits for
64-bit Linux, removes Blood's host runtime, and compiles the rest with Solana's LLVM. The build stops
if the program calls anything Solana lacks, keeps global state or overflows a stack frame.

| File | What it holds |
|---|---|
| [`transfer.blood`](transfer.blood) | The transfer rules |
| [`input.blood`](input.blood) | Reading and writing accounts; all the raw memory access |
| [`main.blood`](main.blood) | The entrypoint |

## Build and test

You need Blood 0.0.19 on your `PATH` (or `BLOOD` set to it), LLVM 22 (`brew install llvm@22`), Solana platform-tools v1.57 and Rust.

```sh
python3 sbf/build.py                   # writes build/blood_token.so
cd tests
cargo test                             # edge cases and 20,000 random transfers
CASES=2000000 cargo test random        # under a minute
cargo run --example bench              # the table above
```

The tests run each transfer through all three programs and compare the result and every account.
Every random case must match p-token, including cases with a corrupted byte in an account. SPL Token
may differ, as it does from p-token: it rewrites both accounts even when moving zero tokens, doesn't
recognise Token-2022 multisigs, and rejects some corrupt fields that p-token ignores.

Blood is stricter than p-token on three states a real mint or multisig can't reach: it refuses an
overflowing balance, wrapped SOL with too few lamports, and a multisig listing more than 11 signers.

## See it on a mainnet fork

[`demo/demo.ts`](demo/demo.ts) forks mainnet with [Surfpool](https://github.com/txtx/surfpool),
replaces the token program's code at its real address, then moves USDC and tries to steal some.
[Watch the video](demo/demo.mp4), or build the program and run it:

```sh
cd demo
bun install
bun demo.ts
```

Mainnet is only read. The fork, and everything done to it, stays on your machine. Only `Transfer`
works after the swap, so other token instructions fail on the fork.

## Reference programs

`reference/` holds the two programs compared against, both from
[solana-program/token](https://github.com/solana-program/token) (Apache-2.0):

- `p_token_mainnet.so`: dumped from mainnet on 2026-12-23 with
  `solana program dump TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA`. Identical to the
  `p-token@v1.0.0` release.
- `spl_token_3.5.0.so`: the copy bundled with the `litesvm` 0.13.1 crate
