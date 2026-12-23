//! Runs the same token transfer through three programs: Blood's, and the two references.

use mollusk_svm::{Mollusk, program::loader_keys::LOADER_V3};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;

pub const TOKEN_PROGRAM: Pubkey = Pubkey::from_str_const("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
pub const TOKEN_2022: Pubkey = Pubkey::from_str_const("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");
pub const RENT: u64 = 2_039_280;

pub const BLOOD: &str = "../build/blood_token.so";
pub const P_TOKEN: &str = "../reference/p_token_mainnet.so";
pub const SPL_TOKEN: &str = "../reference/spl_token_3.5.0.so";

/// Loads a program at the real token program's address, so all three see identical input.
pub fn load(path: &str) -> Mollusk {
    let path = format!("{}/{path}", env!("CARGO_MANIFEST_DIR"));
    let elf = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}; run `python3 sbf/build.py` first"));
    let mut vm = Mollusk::default();
    // Corrupted accounts can end below the minimum balance. Compare the programs anyway.
    vm.config.rent_exempt_checks = false;
    vm.add_program_with_loader_and_elf(&TOKEN_PROGRAM, &LOADER_V3, &elf);
    vm
}

pub fn key(n: u8) -> Pubkey {
    Pubkey::new_from_array([n; 32])
}

#[derive(Clone, Debug)]
pub struct Token {
    pub mint: Pubkey,
    pub owner: Pubkey,
    pub amount: u64,
    pub delegate: Option<(Pubkey, u64)>,
    pub state: u8,
    pub native: bool,
}

impl Token {
    pub fn new(owner: Pubkey, amount: u64) -> Self {
        Self { mint: key(1), owner, amount, delegate: None, state: 1, native: false }
    }

    pub fn account(&self) -> Account {
        let mut data = vec![0; 165];
        data[..32].copy_from_slice(self.mint.as_ref());
        data[32..64].copy_from_slice(self.owner.as_ref());
        data[64..72].copy_from_slice(&self.amount.to_le_bytes());
        if let Some((delegate, allowance)) = self.delegate {
            data[72] = 1;
            data[76..108].copy_from_slice(delegate.as_ref());
            data[121..129].copy_from_slice(&allowance.to_le_bytes());
        }
        data[108] = self.state;
        let mut lamports = RENT;
        if self.native {
            data[109] = 1;
            data[113..121].copy_from_slice(&RENT.to_le_bytes());
            lamports += self.amount;
        }
        Account { lamports, data, owner: TOKEN_PROGRAM, ..Account::default() }
    }
}

pub fn wallet() -> Account {
    Account { lamports: 1, ..Account::default() }
}

pub fn multisig(required: u8, signers: &[Pubkey]) -> Account {
    let mut data = vec![0; 355];
    data[0] = required;
    data[1] = signers.len() as u8;
    data[2] = 1;
    for (slot, signer) in data[3..].chunks_mut(32).zip(signers) {
        slot.copy_from_slice(signer.as_ref());
    }
    Account { lamports: RENT, data, owner: TOKEN_PROGRAM, ..Account::default() }
}

#[derive(Clone, Debug)]
pub struct Case {
    pub accounts: Vec<(Pubkey, Account)>,
    pub metas: Vec<AccountMeta>,
    pub data: Vec<u8>,
}

pub fn transfer_data(amount: u64) -> Vec<u8> {
    [&[3], &amount.to_le_bytes()[..]].concat()
}

impl Case {
    /// Moves `amount` from account 10 to account 11, signed by `authority`.
    pub fn new(source: &Token, destination: &Token, authority: Pubkey, amount: u64) -> Self {
        Self {
            accounts: vec![
                (key(10), source.account()),
                (key(11), destination.account()),
                (authority, wallet()),
            ],
            metas: vec![
                AccountMeta::new(key(10), false),
                AccountMeta::new(key(11), false),
                AccountMeta::new_readonly(authority, true),
            ],
            data: transfer_data(amount),
        }
    }

    /// Adds an account after the authority, as multisig signers are.
    pub fn with_signer(mut self, signer: Pubkey, signed: bool) -> Self {
        if !self.accounts.iter().any(|(k, _)| *k == signer) {
            self.accounts.push((signer, wallet()));
        }
        self.metas.push(AccountMeta::new_readonly(signer, signed));
        self
    }

    pub fn run(&self, vm: &Mollusk) -> Outcome {
        let instruction = Instruction { program_id: TOKEN_PROGRAM, accounts: self.metas.clone(), data: self.data.clone() };
        let result = vm.process_instruction(&instruction, &self.accounts);
        Outcome { result: result.raw_result, accounts: result.resulting_accounts, compute: result.compute_units_consumed }
    }
}

#[derive(Debug)]
pub struct Outcome {
    pub result: Result<(), InstructionError>,
    pub accounts: Vec<(Pubkey, Account)>,
    pub compute: u64,
}

impl Outcome {
    pub fn token_amount(&self, index: usize) -> u64 {
        u64::from_le_bytes(self.accounts[index].1.data[64..72].try_into().unwrap())
    }
}
