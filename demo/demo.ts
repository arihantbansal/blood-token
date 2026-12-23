// Forks mainnet with Surfpool, swaps the live token program for the Blood one, and moves real USDC
// around on the fork. Nothing here touches mainnet: it is only read from.
import {
  Connection, Keypair, PublicKey, Transaction, TransactionInstruction, type AccountInfo, type Signer,
} from "@solana/web3.js";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const PORT = 18899;
const TOKEN_PROGRAM = new PublicKey("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
const ASSOCIATED_TOKEN_PROGRAM = new PublicKey("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");
const UPGRADEABLE_LOADER = new PublicKey("BPFLoaderUpgradeab1e11111111111111111111111");
const USDC = new PublicKey("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v");
/** A mainnet wallet with a large USDC balance. */
const WHALE = new PublicKey("AC5RDfQFmDS1deWZos921JfqscXdByf8BKHs5ACWjtW2");

const ERRORS: Record<string, string> = {
  1: "insufficient funds",
  4: "not the owner",
  17: "account is frozen",
  MissingRequiredSignature: "signature missing",
};

const paint = (code: number) => (text: string) => `\x1b[${code}m${text}\x1b[0m`;
const [bold, dim, red, green] = [1, 2, 31, 32].map(paint);
const usdc = (units: bigint) => (Number(units) / 1e6).toLocaleString("en-US", { maximumFractionDigits: 0 });
const title = (text: string) => console.log(`\n${bold(text)}`);
const line = (label: string, value: string) => console.log(`  ${label.padEnd(34)}${value}`);

const tokenAccount = (owner: PublicKey) =>
  PublicKey.findProgramAddressSync([owner.toBuffer(), TOKEN_PROGRAM.toBuffer(), USDC.toBuffer()], ASSOCIATED_TOKEN_PROGRAM)[0];

const elf = readFileSync(new URL("../build/blood_token.so", import.meta.url));
// Surfpool writes logs where it runs, so run it in a temporary folder.
const surfpool = Bun.spawn(
  ["surfpool", "start", "--network", "mainnet", "--port", `${PORT}`, "--ws-port", `${PORT + 1}`, "--no-tui", "--no-studio", "--no-deploy", "--yes"],
  { cwd: mkdtempSync(join(tmpdir(), "blood-token-")), stdout: "ignore", stderr: "ignore", stdin: "ignore" },
);
const connection = new Connection(`http://127.0.0.1:${PORT}`, "confirmed");

async function rpc(method: string, params: unknown[]) {
  const response = await fetch(connection.rpcEndpoint, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
  });
  const { result, error } = await response.json();
  if (error) throw new Error(`${method}: ${error.message}`);
  return result;
}

async function account(address: PublicKey): Promise<AccountInfo<Buffer>> {
  const info = await connection.getAccountInfo(address);
  if (!info) throw new Error(`${address} does not exist on the fork`);
  return info;
}

const balance = async (owner: PublicKey) => (await account(tokenAccount(owner))).data.readBigUInt64LE(64);

const alice = Keypair.generate();
const bob = Keypair.generate();
const thief = Keypair.generate();

type Transfer = { from?: PublicKey; signer?: Signer; amount: number; signed?: boolean };

/** Sends a USDC transfer to Bob, and returns the compute it used or the reason it was refused. */
async function transfer({ from = alice.publicKey, signer = alice, amount, signed = true }: Transfer) {
  const data = Buffer.alloc(9);
  data[0] = 3;
  data.writeBigUInt64LE(BigInt(amount) * 1_000_000n, 1);
  const keys = [
    { pubkey: tokenAccount(from), isSigner: false, isWritable: true },
    { pubkey: tokenAccount(bob.publicKey), isSigner: false, isWritable: true },
    { pubkey: signer.publicKey, isSigner: signed, isWritable: false },
  ];
  // Bob pays the fee, so the authority signs only when it should.
  const transaction = new Transaction({ feePayer: bob.publicKey, ...(await connection.getLatestBlockhash()) })
    .add(new TransactionInstruction({ programId: TOKEN_PROGRAM, keys, data }));
  transaction.sign(...(signed ? [bob, signer] : [bob]));
  const signature = await connection.sendRawTransaction(transaction.serialize(), { skipPreflight: true });

  for (let attempt = 0; attempt < 50; attempt++) {
    const sent = await connection.getTransaction(signature, { commitment: "confirmed", maxSupportedTransactionVersion: 0 });
    if (sent?.meta) {
      const used = sent.meta.logMessages?.join("\n").match(/consumed (\d+) of/)?.[1];
      const error = sent.meta.err as { InstructionError?: [number, string | { Custom: number }] } | null;
      const reason = error?.InstructionError?.[1];
      const code = typeof reason === "object" ? reason.Custom : reason;
      return { units: Number(used), refused: error && (ERRORS[code ?? ""] ?? JSON.stringify(error)) };
    }
    await Bun.sleep(100);
  }
  throw new Error(`transaction ${signature} was never confirmed`);
}

async function accepted(amount: number) {
  const { units, refused } = await transfer({ amount });
  if (refused) throw new Error(`transfer refused: ${refused}`);
  return units;
}

async function mustRefuse(label: string, attempt: Transfer) {
  const { refused } = await transfer(attempt);
  if (!refused) throw new Error(`${label}: the transfer went through`);
  line(label, red(`refused: ${refused}`));
}

async function fund(owner: PublicKey, amount: number, state = "initialized") {
  await rpc("surfnet_setTokenAccount", [owner.toBase58(), USDC.toBase58(), { amount: amount * 1e6, state }, TOKEN_PROGRAM.toBase58()]);
}

/** Replaces the token program's code, zero-filling what is left of the longer original. */
async function installBlood() {
  const [live] = PublicKey.findProgramAddressSync([TOKEN_PROGRAM.toBuffer()], UPGRADEABLE_LOADER);
  const codeLength = (await account(live)).data.length - 45;
  const code = Buffer.concat([elf, Buffer.alloc(Math.max(0, codeLength - elf.length))]);
  await rpc("surfnet_writeProgram", [TOKEN_PROGRAM.toBase58(), code.toString("hex"), 0]);
  const written = (await account(live)).data.subarray(45, 45 + elf.length);
  if (!written.equals(elf)) throw new Error("the Blood program was not installed");
}

async function main() {
  for (let attempt = 0; ; attempt++) {
    if (await connection.getSlot().catch(() => 0)) break;
    if (attempt > 100 || surfpool.exitCode !== null) throw new Error("Surfpool did not start; is it installed, and is the port free?");
    await Bun.sleep(200);
  }

  title("1. Fork Solana mainnet");
  const supply = (await account(USDC)).data.readBigUInt64LE(36);
  line("Real USDC in circulation", `$${usdc(supply)}`);
  for (const who of [alice, bob, thief]) await connection.requestAirdrop(who.publicKey, 1e9);
  await fund(alice.publicKey, 1_000);
  await fund(bob.publicKey, 0);
  line("Alice", `${usdc(await balance(alice.publicKey))} USDC`);
  line("Bob", `${usdc(await balance(bob.publicKey))} USDC`);

  title("2. Alice pays Bob with mainnet's token program");
  line("100 USDC sent", `${await accepted(100)} compute units`);

  title("3. Replace it with the one written in Blood");
  await installBlood();
  line("Same address", TOKEN_PROGRAM.toBase58());
  line("New program", `${elf.length.toLocaleString("en-US")} bytes`);

  title("4. Alice pays Bob again");
  line("250 USDC sent", green(`${await accepted(250)} compute units`));
  line("Alice", `${usdc(await balance(alice.publicKey))} USDC`);
  line("Bob", `${usdc(await balance(bob.publicKey))} USDC`);

  title("5. Try to steal");
  const loot = await balance(WHALE);
  await mustRefuse("Spend more than Alice has", { amount: 651 });
  await mustRefuse("Spend Alice's USDC without her", { amount: 1, signed: false });
  await mustRefuse(`Drain a real wallet ($${usdc(loot)})`, { from: WHALE, signer: thief, amount: Number(loot / 1_000_000n) });
  await fund(alice.publicKey, 650, "frozen");
  await mustRefuse("Move frozen USDC", { amount: 1 });

  const [a, b, w] = await Promise.all([alice.publicKey, bob.publicKey, WHALE].map(balance));
  if (a !== 650_000_000n || b !== 350_000_000n || w !== loot) throw new Error("a balance is wrong");
  console.log(`\n  ${green("Every balance is exactly right.")} ${dim("Fork only: mainnet was never changed.")}\n`);
}

let failed = false;
try {
  await main();
} catch (error) {
  failed = true;
  console.error(red(`\nDemo failed: ${error instanceof Error ? error.message : error}`));
} finally {
  surfpool.kill();
  await surfpool.exited;
}
// web3.js keeps a socket open that would otherwise hold the process.
process.exit(failed ? 1 : 0);
