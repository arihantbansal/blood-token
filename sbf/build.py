#!/usr/bin/env python3
"""Compile this Blood package to a Solana program: build/blood_token.so

Blood has no Solana target, so this takes the 64-bit LLVM IR it emits for Linux, drops Blood's
host runtime (crash handlers, thread state), and gives the rest to Solana's own LLVM.
Anything it does not recognise stops the build.
"""
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "build"
BLOOD_VERSION = "0.0.19"
PLATFORM_TOOLS = "v1.57"
SYSCALLS = {"abort"}


def run(*args, **kwargs):
    done = subprocess.run([str(a) for a in args], capture_output=True, text=True, stdin=subprocess.DEVNULL, **kwargs)
    # Solana's clang reports a too-large stack frame as an error but still exits 0.
    if done.returncode or re.search(r"\berror\b", done.stderr, flags=re.I):
        sys.exit(f"build failed: {' '.join(map(str, args))}\n{done.stdout}{done.stderr}")
    return done.stdout


def blood():
    path = os.environ.get("BLOOD") or shutil.which("blood")
    if not path:
        sys.exit(f"Blood not found: install Blood {BLOOD_VERSION} or set BLOOD to its path")
    version = run(path, "--version").split()[1]
    if version != BLOOD_VERSION:
        sys.exit(f"Blood {version} found, but this build only knows the IR of {BLOOD_VERSION}")
    return path


def solana_ir(ir):
    """Retargets Blood's linked IR and replaces the runtime hooks it calls."""
    ir = re.sub(r"^@llvm\.global_ctors.*\n", "", ir, flags=re.M)
    ir = re.sub(r"^target (triple|datalayout).*\n", "", ir, flags=re.M)
    # BPF is the closest target stock LLVM knows; Solana's clang sets the real one.
    ir = 'target datalayout = "e-m:e-p:64:64-i64:64-i128:128-n32:64-S128"\ntarget triple = "bpfel"\n' + ir
    ir = re.sub(r'"(target-cpu|target-features|tune-cpu|probe-stack|stack-probe-size|frame-pointer)"="[^"]*"', "", ir)
    # Padding between functions is zero bytes, which Solana's verifier rejects as an unknown opcode.
    ir = re.sub(r"^(define .*?) align \d+( .*\{|\s*\{)$", r"\1\2", ir, flags=re.M)
    # A Solana program is one thread with no saved state, so thread state is a constant zero.
    ir = re.sub(r"thread_local(\([a-z]+\))? ", "", ir)
    ir = re.sub(
        r'call [\w() ]*?ptr @llvm\.threadlocal\.address\.p0\(ptr [^@]*(@[\w.$"]+)\)', r"getelementptr i8, ptr \1, i64 0", ir
    )
    ir = re.sub(r"^declare .*@llvm\.threadlocal.*\n", "", ir, flags=re.M)
    ir = re.sub(r"^@__blood_rt_tls = .*", "@__blood_rt_tls = internal constant [64 x i64] zeroinitializer", ir, flags=re.M)

    # The export wrapper saves that state with volatile stores, which would otherwise survive.
    ir = re.sub(r"\b(store|load) volatile ([^\n]*ptr %cs_save\b)", r"\1 \2", ir)

    def define(names, body):
        nonlocal ir
        ir = re.sub(
            rf"^declare [^\n@]*void (@__blood_(?:{names})\w*)\((.*?)\)[^)\n]*$",
            lambda m: f"define internal void {m[1]}({m[2]}) {{\n{body}\n}}",
            ir,
            flags=re.M,
        )

    define("trap", "  call void @abort()\n  unreachable")
    define("blame|export_enter|export_leave", "  ret void")
    return ir + "\ndeclare void @abort() noreturn\n"


def main():
    llvm = Path(os.environ.get("LLVM_BIN", "/opt/homebrew/opt/llvm@22/bin"))
    solana = Path.home() / f".cache/solana/{PLATFORM_TOOLS}/platform-tools/llvm/bin"
    solana = Path(os.environ.get("SOLANA_LLVM_BIN", solana))
    for tool in (llvm / "opt", llvm / "llvm-link", solana / "clang", solana / "ld.lld"):
        if not tool.exists():
            sys.exit(f"{tool} not found: install LLVM 22 (LLVM_BIN) and platform-tools {PLATFORM_TOOLS} (SOLANA_LLVM_BIN)")

    ir_dir = OUT / "ir"
    shutil.rmtree(ir_dir, ignore_errors=True)
    OUT.mkdir(exist_ok=True)
    run(blood(), "build", "blood_token.main", "--target", "linux-arm64", "--emit", "ir", "-o", ir_dir, cwd=ROOT)
    shards = [p for p in sorted(ir_dir.glob("*.ll")) if not p.name.endswith("-rt.ll")]
    linked, retargeted, final = OUT / "linked.ll", OUT / "retargeted.ll", OUT / "blood_token.ll"
    run(llvm / "llvm-link", "-S", *shards, "-o", linked)
    retargeted.write_text(solana_ir(linked.read_text()))
    keep = "-internalize-public-api-list=entrypoint"
    run(llvm / "opt", "-S", "-passes=internalize,globaldce", keep, retargeted, "-o", final)
    for function in re.findall(r"^define .*?^}", final.read_text(), flags=re.M | re.S):
        name = re.search(r'@("[^"]+"|[\w.$]+)', function)[1]
        if "@__blood_rt_tls" in function and name != "entrypoint":
            sys.exit(f"{name} uses Blood's thread state, which this build replaces with a constant zero")
    run(llvm / "opt", "-S", "-passes=default<O3>,globaldce", final, "-o", final)

    ir = final.read_text()
    if not re.search(r"^define .*@entrypoint\(", ir, flags=re.M):
        sys.exit("no `entrypoint` in the output: is it exported and reachable from main?")
    if state := re.findall(r"^(@\S+) = .*\bglobal\b", ir, flags=re.M):
        sys.exit(f"Solana programs cannot have writable globals: {state}")
    if " asm " in ir or "llvm.aarch64" in ir:
        sys.exit("the program contains Arm-only code")

    final.write_text(re.sub(r"^target (triple|datalayout).*\n", "", ir, flags=re.M))
    obj, so = OUT / "blood_token.o", OUT / "blood_token.so"
    # "generic" is SBPF version 0, the one mainnet's token program uses.
    run(solana / "clang", "--target=sbf-solana-solana", "-mcpu=generic", "-O3", "-fPIC", "-w", "-c", "-x", "ir", final, "-o", obj)
    run(solana / "ld.lld", "-z", "notext", "-shared", "--Bdynamic", "-s", ROOT / "sbf/program.ld", "--entry", "entrypoint", "-o", so, obj)
    # Checked last because LLVM can still add calls, such as memcpy, while generating code.
    symbols = run(solana / "llvm-readelf", "--dyn-syms", "--wide", so)
    unknown = set(re.findall(r" UND (\S+)", symbols)) - SYSCALLS
    if unknown:
        so.unlink()
        sys.exit(f"the program calls {sorted(unknown)}, which Solana does not provide")
    print(f"{so.relative_to(ROOT)}: {so.stat().st_size:,} bytes")


if __name__ == "__main__":
    main()
