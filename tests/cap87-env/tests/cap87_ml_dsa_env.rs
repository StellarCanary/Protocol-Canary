//! Local Soroban host-function conformance tests for Protocol 30 CAP-87
//! (`ml_dsa_44_verify`, `ml_dsa_65_verify`, `ml_dsa_87_verify`).
//!
//! Reference:
//! https://github.com/stellar/rs-soroban-sdk/blob/v30.0.0/soroban-sdk/src/tests/crypto_ml_dsa.rs
//!
//! # Expected error for the negative cases
//!
//! The pinned SDK reference above expects `Error(Crypto, InvalidInput)` for
//! every rejected verification, and so do the negative tests here. That code
//! is only visible inside the contract frame: a generated `try_*` client goes
//! through the host's `try_call`, which narrows every non-contract error to
//! `Error(Context, InvalidAction)`. An assertion on the client result alone
//! would therefore also accept an unrelated host failure, so each negative
//! test runs the contract function under `Env::try_as_contract`, which
//! returns the host's original structured error, and asserts on that.

use ml_dsa::{MlDsa44, MlDsa65, MlDsa87, MlDsaParams, SigningKey};
use soroban_sdk::{
    contract, contractimpl, symbol_short,
    xdr::{ScErrorCode, ScErrorType},
    Bytes, BytesN, Env, Error, InvokeError,
};

const TEST_SEED: [u8; 32] = [0x42; 32];
const ALT_SEED: [u8; 32] = [0x99; 32];
const MESSAGE: &[u8] = b"Stellar Protocol 30 CAP-87 host conformance";
const CONTEXT: &[u8] = b"stellar-canary/cap-87";

#[contract]
pub struct MlDsaVerifyContract;

#[contractimpl]
impl MlDsaVerifyContract {
    pub fn verify_44(env: Env, pk: BytesN<1312>, msg: Bytes, sig: BytesN<2420>, ctx: Bytes) {
        env.crypto().ml_dsa_44_verify(&pk, &msg, &sig, &ctx);
    }

    pub fn verify_65(env: Env, pk: BytesN<1952>, msg: Bytes, sig: BytesN<3309>, ctx: Bytes) {
        env.crypto().ml_dsa_65_verify(&pk, &msg, &sig, &ctx);
    }

    pub fn verify_87(env: Env, pk: BytesN<2592>, msg: Bytes, sig: BytesN<4627>, ctx: Bytes) {
        env.crypto().ml_dsa_87_verify(&pk, &msg, &sig, &ctx);
    }
}

fn sign_fixture<P: MlDsaParams>(seed: [u8; 32], msg: &[u8], ctx: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let sk = SigningKey::<P>::from_seed(&seed.into());
    let expanded = sk.expanded_key();
    let vk = expanded.verifying_key();
    let sig = expanded
        .sign_deterministic(msg, ctx)
        .expect("deterministic signing should succeed");
    (vk.encode().to_vec(), sig.encode().to_vec())
}

fn bytes_from_slice(env: &Env, data: &[u8]) -> Bytes {
    Bytes::from_slice(env, data)
}

fn bytes_n<const N: usize>(env: &Env, data: &[u8]) -> BytesN<N> {
    let arr: [u8; N] = data.try_into().expect("exact length");
    BytesN::from_array(env, &arr)
}

/// Asserts that a contract frame failed with exactly
/// `Error(Crypto, InvalidInput)`; success or any other error panics.
#[track_caller]
fn assert_crypto_invalid_input(result: Result<(), Result<Error, InvokeError>>, case: &str) {
    let expected = Error::from_type_and_code(ScErrorType::Crypto, ScErrorCode::InvalidInput);
    assert_eq!(result, Err(Ok(expected)), "{case}");
}

/// The negative tests must not be satisfied by just any host error.
#[test]
#[should_panic(expected = "unrelated host error")]
fn an_unrelated_host_error_does_not_satisfy_the_assertion() {
    let env = Env::default();
    let contract_id = env.register(MlDsaVerifyContract, ());
    // Extending the TTL of a missing entry is Error(Storage, MissingValue).
    let result = env.try_as_contract::<(), Error>(&contract_id, || {
        env.storage()
            .persistent()
            .extend_ttl(&symbol_short!("missing"), 1, 100);
    });
    let storage_error = Error::from_type_and_code(ScErrorType::Storage, ScErrorCode::MissingValue);
    // Checked without `assert!` so that the only panic carrying the expected
    // message is the one raised by the assertion under test.
    if result != Err(Ok(storage_error)) {
        panic!("setup: expected {storage_error:?}, got {result:?}");
    }
    assert_crypto_invalid_input(result, "unrelated host error");
}

#[test]
#[should_panic(expected = "successful call")]
fn a_successful_call_does_not_satisfy_the_assertion() {
    assert_crypto_invalid_input(Ok(()), "successful call");
}

macro_rules! cap87_suite {
    ($mod_name:ident, $param:ty, $method:ident, $try_method:ident, $pk_len:literal, $sig_len:literal) => {
        mod $mod_name {
            use super::*;

            fn setup() -> (Env, MlDsaVerifyContractClient<'static>) {
                let env = Env::default();
                let contract_id = env.register(MlDsaVerifyContract, ());
                let client = MlDsaVerifyContractClient::new(&env, &contract_id);
                (env, client)
            }

            /// Asserts that the inputs are rejected with
            /// `Error(Crypto, InvalidInput)`, and that the rejection also
            /// reaches a caller across the contract boundary.
            #[track_caller]
            fn assert_rejected(case: &str, pk: &[u8], msg: &[u8], sig: &[u8], ctx: &[u8]) {
                let (env, client) = setup();
                let pk = bytes_n::<$pk_len>(&env, pk);
                let msg = bytes_from_slice(&env, msg);
                let sig = bytes_n::<$sig_len>(&env, sig);
                let ctx = bytes_from_slice(&env, ctx);

                assert!(
                    client.$try_method(&pk, &msg, &sig, &ctx).is_err(),
                    "{case}: the client call must fail"
                );
                let result = env.try_as_contract::<(), Error>(&client.address, || {
                    MlDsaVerifyContract::$method(env.clone(), pk, msg, sig, ctx)
                });
                assert_crypto_invalid_input(result, case);
            }

            #[test]
            fn valid_empty_context() {
                let (env, client) = setup();
                let (pk, sig) = sign_fixture::<$param>(TEST_SEED, MESSAGE, &[]);
                client.$method(
                    &bytes_n::<$pk_len>(&env, &pk),
                    &bytes_from_slice(&env, MESSAGE),
                    &bytes_n::<$sig_len>(&env, &sig),
                    &bytes_from_slice(&env, &[]),
                );
            }

            #[test]
            fn valid_ordinary_context() {
                let (env, client) = setup();
                let (pk, sig) = sign_fixture::<$param>(TEST_SEED, MESSAGE, CONTEXT);
                client.$method(
                    &bytes_n::<$pk_len>(&env, &pk),
                    &bytes_from_slice(&env, MESSAGE),
                    &bytes_n::<$sig_len>(&env, &sig),
                    &bytes_from_slice(&env, CONTEXT),
                );
            }

            #[test]
            fn valid_max_255_byte_context() {
                let (env, client) = setup();
                let max_ctx = [0xabu8; 255];
                let (pk, sig) = sign_fixture::<$param>(TEST_SEED, MESSAGE, &max_ctx);
                client.$method(
                    &bytes_n::<$pk_len>(&env, &pk),
                    &bytes_from_slice(&env, MESSAGE),
                    &bytes_n::<$sig_len>(&env, &sig),
                    &bytes_from_slice(&env, &max_ctx),
                );
            }

            #[test]
            fn valid_empty_message() {
                let (env, client) = setup();
                let (pk, sig) = sign_fixture::<$param>(TEST_SEED, &[], CONTEXT);
                client.$method(
                    &bytes_n::<$pk_len>(&env, &pk),
                    &bytes_from_slice(&env, &[]),
                    &bytes_n::<$sig_len>(&env, &sig),
                    &bytes_from_slice(&env, CONTEXT),
                );
            }

            #[test]
            fn rejects_wrong_message() {
                let (pk, sig) = sign_fixture::<$param>(TEST_SEED, MESSAGE, CONTEXT);
                let mut wrong_msg = MESSAGE.to_vec();
                wrong_msg[0] ^= 0x01;
                assert_rejected("wrong message", &pk, &wrong_msg, &sig, CONTEXT);
            }

            #[test]
            fn rejects_wrong_context() {
                let (pk, sig) = sign_fixture::<$param>(TEST_SEED, MESSAGE, CONTEXT);
                let mut wrong_ctx = CONTEXT.to_vec();
                wrong_ctx[0] ^= 0x01;
                assert_rejected("wrong context", &pk, MESSAGE, &sig, &wrong_ctx);
            }

            #[test]
            fn rejects_wrong_public_key() {
                let (_pk, sig) = sign_fixture::<$param>(TEST_SEED, MESSAGE, CONTEXT);
                let (alt_pk, _alt_sig) = sign_fixture::<$param>(ALT_SEED, MESSAGE, CONTEXT);
                assert_rejected("wrong public key", &alt_pk, MESSAGE, &sig, CONTEXT);
            }

            #[test]
            fn rejects_corrupted_signature() {
                let (pk, mut sig) = sign_fixture::<$param>(TEST_SEED, MESSAGE, CONTEXT);
                sig[0] ^= 0xff;
                assert_rejected("corrupted signature", &pk, MESSAGE, &sig, CONTEXT);
            }

            #[test]
            fn rejects_oversized_context_over_255_bytes() {
                let (pk, sig) = sign_fixture::<$param>(TEST_SEED, MESSAGE, CONTEXT);
                let overlong_ctx = [0xabu8; 256];
                assert_rejected("256-byte context", &pk, MESSAGE, &sig, &overlong_ctx);
            }
        }
    };
}

cap87_suite!(ml_dsa_44, MlDsa44, verify_44, try_verify_44, 1312, 2420);
cap87_suite!(ml_dsa_65, MlDsa65, verify_65, try_verify_65, 1952, 3309);
cap87_suite!(ml_dsa_87, MlDsa87, verify_87, try_verify_87, 2592, 4627);
