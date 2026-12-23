//! The Blood program must do exactly what the two reference token programs do.

use blood_token_tests::*;
use solana_instruction_error::InstructionError::*;
use std::collections::BTreeMap;

const OWNER: u8 = 20;
const MULTISIG: u8 = 30;

fn tokens(amount: u64) -> Token {
    Token::new(key(OWNER), amount)
}

/// Runs a case on all three programs, requires identical outcomes, and returns Blood's.
fn agree(case: &Case) -> Outcome {
    let blood = case.run(&load(BLOOD));
    for path in [SPL_TOKEN, P_TOKEN] {
        let reference = case.run(&load(path));
        assert_eq!(blood.result, reference.result, "{path}");
        assert_eq!(blood.accounts, reference.accounts, "{path}");
    }
    blood
}

#[test]
fn moves_tokens() {
    let out = agree(&Case::new(&tokens(1_000), &tokens(50), key(OWNER), 300));
    assert_eq!(out.result, Ok(()));
    assert_eq!((out.token_amount(0), out.token_amount(1)), (700, 350));
}

#[test]
fn wrapped_sol_moves_lamports_too() {
    let native = Token { native: true, ..tokens(1_000) };
    let out = agree(&Case::new(&native, &native, key(OWNER), 300));
    assert_eq!(out.result, Ok(()));
    assert_eq!((out.accounts[0].1.lamports, out.accounts[1].1.lamports), (RENT + 700, RENT + 1_300));
}

#[test]
fn delegate_spends_only_its_allowance() {
    let source = Token { delegate: Some((key(21), 300)), ..tokens(1_000) };
    let spend = |amount| agree(&Case::new(&source, &tokens(0), key(21), amount));
    assert_eq!(spend(300).result, Ok(()));
    assert_eq!(spend(300).accounts[0].1.data[72], 0, "a used-up delegate is removed");
    assert_eq!(spend(301).result, Err(Custom(1)));
}

#[test]
fn rejects_theft() {
    let mut unsigned = Case::new(&tokens(10), &tokens(0), key(OWNER), 1);
    unsigned.metas[2].is_signer = false;
    assert_eq!(agree(&unsigned).result, Err(MissingRequiredSignature));
    assert_eq!(agree(&Case::new(&tokens(10), &tokens(0), key(99), 1)).result, Err(Custom(4)));
    assert_eq!(agree(&Case::new(&tokens(10), &tokens(0), key(OWNER), 11)).result, Err(Custom(1)));
}

#[test]
fn multisig_needs_enough_signatures() {
    let source = Token::new(key(MULTISIG), 10);
    let mut case = Case::new(&source, &tokens(0), key(MULTISIG), 1);
    case.accounts[2].1 = multisig(2, &[key(40), key(41), key(42)]);
    case.metas[2].is_signer = false;
    let one = case.with_signer(key(40), true);
    assert_eq!(agree(&one).result, Err(MissingRequiredSignature));
    assert_eq!(agree(&one.clone().with_signer(key(40), true)).result, Err(MissingRequiredSignature));
    assert_eq!(agree(&one.with_signer(key(42), true)).result, Ok(()));
}

/// Tokens can't be created from an account that only looks like a token account.
#[test]
fn refuses_counterfeit_accounts() {
    for amount in [0, 1] {
        for fake in [0, 1] {
            let mut case = Case::new(&tokens(10), &tokens(0), key(OWNER), amount);
            case.accounts[fake].1.owner = key(77);
            assert!(agree(&case).result.is_err(), "account {fake}, amount {amount}");
        }
    }
}

/// p-token honours these too; the original program treats them as ordinary wallets.
#[test]
fn token_2022_multisig_needs_enough_signatures() {
    let mut case = Case::new(&Token::new(key(MULTISIG), 10), &tokens(0), key(MULTISIG), 1);
    case.accounts[2].1 = multisig(2, &[key(40), key(41)]);
    case.accounts[2].1.owner = TOKEN_2022;
    let both = case.clone().with_signer(key(40), true).with_signer(key(41), true);
    for (case, expected) in [(case, Err(MissingRequiredSignature)), (both, Ok(()))] {
        assert_eq!(case.run(&load(BLOOD)).result, expected);
        assert_eq!(case.run(&load(P_TOKEN)).result, expected);
    }
}

/// Impossible with a real mint, whose supply fits in 64 bits, so p-token leaves the check out.
#[test]
fn refuses_to_overflow_a_balance() {
    let case = Case::new(&tokens(10), &tokens(u64::MAX - 5), key(OWNER), 6);
    let blood = case.run(&load(BLOOD));
    assert_eq!(blood.result, Err(Custom(14)));
    assert_eq!(case.run(&load(SPL_TOKEN)).result, Err(Custom(14)));
    assert_eq!(case.run(&load(P_TOKEN)).result, Ok(()));
}

#[test]
fn refuses_other_instructions() {
    for tag in (0..=255u8).filter(|tag| *tag != 3) {
        let mut case = Case::new(&tokens(10), &tokens(0), key(OWNER), 1);
        case.data[0] = tag;
        assert_eq!(case.run(&load(BLOOD)).result, Err(Custom(12)), "instruction {tag}");
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ (z >> 31)) % n
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }

    /// Mostly tiny, sometimes differing only in the high bits. Two never add up past 64 bits.
    fn amount(&mut self) -> u64 {
        self.below(6) + if self.one_in(6) { [1 << 32, 1 << 62][self.below(2) as usize] } else { 0 }
    }

    fn token(&mut self) -> Token {
        let owner = if self.one_in(3) { MULTISIG } else { OWNER + self.below(2) as u8 };
        Token {
            mint: key(if self.one_in(12) { 2 } else { 1 }),
            owner: key(owner),
            amount: self.amount(),
            delegate: self.one_in(2).then(|| (key([21, 22, MULTISIG][self.below(3) as usize]), self.amount())),
            state: if self.one_in(8) { self.below(4) as u8 } else { 1 },
            native: self.one_in(4),
        }
    }

    /// Small values and few keys, so that the interesting coincidences happen often.
    /// Also says whether an account was corrupted.
    fn case(&mut self) -> (Case, bool) {
        let (mut source, destination) = (self.token(), self.token());
        if self.one_in(20) {
            source.owner = key(10 + self.below(2) as u8);
        }
        let authority = match self.below(8) {
            0 => key(OWNER + self.below(4) as u8),
            1..=3 => source.delegate.map_or(source.owner, |(delegate, _)| delegate),
            _ => source.owner,
        };
        let mut case = Case::new(&source, &destination, authority, self.amount());
        if authority == key(10) || authority == key(11) {
            case.accounts.truncate(2);
        } else if authority == key(MULTISIG) && !self.one_in(10) {
            let signers: Vec<_> = (0..1 + self.below(11)).map(|_| key(40 + self.below(4) as u8)).collect();
            case.accounts[2].1 = multisig(self.below(4) as u8, &signers);
            if self.one_in(10) {
                case.accounts[2].1.data[2] = self.below(3) as u8;
            }
            if self.one_in(5) {
                case.accounts[2].1.owner = [Default::default(), TOKEN_2022][self.below(2) as usize];
            }
        } else if self.one_in(6) {
            case.accounts[2].1.data = vec![7; self.below(400) as usize];
        }
        case.metas[2].is_signer = !self.one_in(6);
        for _ in 0..self.below(12) {
            let signer = key(if self.one_in(8) { 10 } else { 40 + self.below(4) as u8 });
            let signed = !self.one_in(8);
            case = case.with_signer(signer, signed);
        }
        // Keys that match except for one byte: in the mint, owner, delegate or a multisig's list.
        if self.one_in(8) {
            let account = self.below(case.accounts.len().min(3) as u64) as usize;
            let start = [0, 32, 76][self.below(3) as usize] + self.below(32) as usize;
            if let Some(byte) = case.accounts[account].1.data.get_mut(start) {
                *byte ^= 1;
            }
        }
        // Any byte at all, to reach states no token program would write.
        let corrupt = self.one_in(4);
        if corrupt {
            let account = self.below(case.accounts.len().min(3) as u64) as usize;
            let data = &mut case.accounts[account].1.data;
            if !data.is_empty() {
                let i = self.below(data.len() as u64) as usize;
                data[i] = self.below(256) as u8;
            }
        }
        if self.one_in(8) {
            case.metas[1] = case.metas[0].clone();
        }
        if self.one_in(25) {
            case.metas.truncate(self.below(4) as usize);
        }
        if self.one_in(25) {
            case.data.truncate(1 + self.below(9) as usize);
        }
        if self.one_in(10) {
            case.data.extend([9; 3]);
        }
        if self.one_in(25) {
            let i = self.below(2) as usize;
            case.accounts[i].1.data.resize([0, 82, 164, 166, 355][self.below(5) as usize], 0);
        }
        if self.one_in(25) {
            case.accounts[self.below(2) as usize].1.owner = key(77);
        }
        if self.one_in(25) {
            let i = self.below(2) as usize;
            if let Some(meta) = case.metas.get_mut(i) {
                meta.is_writable = false;
            }
        }
        (case, corrupt)
    }
}

/// The corrupt states where Blood refuses a transfer that p-token crashes on or lets through.
fn is_stricter(case: &Case, ours: &Outcome) -> bool {
    let overflows = ours.result == Err(Custom(14));
    let too_many_signers = case.accounts.get(2).is_some_and(|(_, a)| a.data.len() == 355 && a.data[1] > 11);
    overflows || (too_many_signers && ours.result == Err(InvalidAccountData))
}

#[test]
fn random_transfers_match_both_references() {
    const THREADS: u64 = 4;
    let cases: u64 = std::env::var("CASES").map_or(20_000, |n| n.parse().expect("CASES must be a number"));
    let mut seen: BTreeMap<String, u64> = BTreeMap::new();
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..THREADS)
            .map(|thread| {
                scope.spawn(move || {
                    let (blood, p_token, spl_token) = (load(BLOOD), load(P_TOKEN), load(SPL_TOKEN));
                    let mut seen: BTreeMap<String, u64> = BTreeMap::new();
                    for seed in (thread..cases).step_by(THREADS as usize) {
                        let (case, corrupt) = Random(seed << 20).case();
                        let ours = case.run(&blood);
                        let (p_token, spl_token) = (case.run(&p_token), case.run(&spl_token));
                        if ours.result == p_token.result {
                            assert_eq!(ours.accounts, p_token.accounts, "seed {seed}: accounts\n{case:#?}");
                        } else {
                            assert!(is_stricter(&case, &ours), "seed {seed}: {:?} here, {:?} in p-token\n{case:#?}", ours.result, p_token.result);
                        }
                        if ours.result == spl_token.result {
                            assert_eq!(ours.accounts, spl_token.accounts, "seed {seed}: accounts\n{case:#?}");
                        } else {
                            // The original rewrites both accounts even when nothing moves, so moving
                            // zero can fail there on accounts the newer programs never write. It also
                            // doesn't know Token-2022's multisigs, and reads some corrupt bytes
                            // that p-token ignores.
                            let moves_nothing = case.data[1..9] == [0; 8];
                            let token_2022 = case.accounts.get(2).is_some_and(|(_, a)| a.owner == TOKEN_2022);
                            assert!(corrupt || moves_nothing || token_2022, "seed {seed}: SPL Token gave {:?}\n{case:#?}", spl_token.result);
                        }
                        *seen.entry(format!("{:?}", ours.result)).or_default() += 1;
                    }
                    seen
                })
            })
            .collect();
        for worker in workers {
            for (result, count) in worker.join().expect("a case disagreed") {
                *seen.entry(result).or_default() += count;
            }
        }
    });
    println!("{seen:#?}");
    assert!(seen["Ok(())"] > cases / 10, "too few transfers succeed for this to mean much");
    assert!(seen.len() >= 10, "too few kinds of failure were reached");
}
