//! Prints the compute units each program uses for the same transfers.

use blood_token_tests::*;

fn main() {
    let (owner, delegate, shared) = (key(20), key(21), key(30));
    let plain = Token::new(owner, 1_000);
    let native = Token { native: true, ..plain.clone() };
    let delegated = Token { delegate: Some((delegate, 500)), ..plain.clone() };

    let mut to_self = Case::new(&plain, &plain, owner, 300);
    to_self.metas[1] = to_self.metas[0].clone();
    let mut by_vault = Case::new(&plain, &plain, owner, 300);
    by_vault.accounts[2].1.data = vec![7; 80];
    let extra_account = Case::new(&plain, &plain, owner, 300).with_signer(key(50), false);
    let mut by_multisig = Case::new(&Token::new(shared, 1_000), &plain, shared, 300);
    by_multisig.accounts[2].1 = multisig(2, &[key(40), key(41), key(42)]);
    by_multisig.metas[2].is_signer = false;

    let cases = [
        ("Ordinary transfer", Case::new(&plain, &plain, owner, 300)),
        ("Wrapped SOL", Case::new(&native, &native, owner, 300)),
        ("By a delegate", Case::new(&delegated, &plain, delegate, 300)),
        ("Authority with 80 bytes of data", by_vault),
        ("With an unused extra account", extra_account),
        ("To the same account", to_self),
        ("2-of-3 multisig", by_multisig.clone().with_signer(key(40), true).with_signer(key(42), true)),
        ("2-of-3 multisig, 60 extra accounts", (100..160).fold(by_multisig.with_signer(key(40), true).with_signer(key(42), true), |case, n| case.with_signer(key(n), false))),
    ];
    let programs = [load(SPL_TOKEN), load(P_TOKEN), load(BLOOD)];
    println!("| Transfer | SPL Token 3.5.0 | p-token (mainnet) | Blood |\n|---|---:|---:|---:|");
    for (name, case) in cases {
        let units = programs.each_ref().map(|vm| {
            let out = case.run(vm);
            assert_eq!(out.result, Ok(()), "{name}");
            out.compute
        });
        println!("| {name} | {} | {} | {} |", units[0], units[1], units[2]);
    }
}
