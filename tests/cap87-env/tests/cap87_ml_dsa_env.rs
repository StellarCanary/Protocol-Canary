//! Local Soroban host-function conformance tests for Protocol 30 CAP-87
//! (`ml_dsa_44_verify`, `ml_dsa_65_verify`, `ml_dsa_87_verify`).
//!
//! Reference:
//! https://github.com/stellar/rs-soroban-sdk/blob/v30.0.0/soroban-sdk/src/tests/crypto_ml_dsa.rs

use ml_dsa::{MlDsa44, MlDsa65, MlDsa87, MlDsaParams, SigningKey};
use soroban_sdk::{contract, contractimpl, Bytes, BytesN, Env};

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
                let (env, client) = setup();
                let (pk, sig) = sign_fixture::<$param>(TEST_SEED, MESSAGE, CONTEXT);
                let mut wrong_msg = MESSAGE.to_vec();
                wrong_msg[0] ^= 0x01;
                let res = client.$try_method(
                    &bytes_n::<$pk_len>(&env, &pk),
                    &bytes_from_slice(&env, &wrong_msg),
                    &bytes_n::<$sig_len>(&env, &sig),
                    &bytes_from_slice(&env, CONTEXT),
                );
                assert!(res.is_err(), "wrong message must fail host verification");
            }

            #[test]
            fn rejects_wrong_context() {
                let (env, client) = setup();
                let (pk, sig) = sign_fixture::<$param>(TEST_SEED, MESSAGE, CONTEXT);
                let mut wrong_ctx = CONTEXT.to_vec();
                wrong_ctx[0] ^= 0x01;
                let res = client.$try_method(
                    &bytes_n::<$pk_len>(&env, &pk),
                    &bytes_from_slice(&env, MESSAGE),
                    &bytes_n::<$sig_len>(&env, &sig),
                    &bytes_from_slice(&env, &wrong_ctx),
                );
                assert!(res.is_err(), "wrong context must fail host verification");
            }

            #[test]
            fn rejects_wrong_public_key() {
                let (env, client) = setup();
                let (_pk, sig) = sign_fixture::<$param>(TEST_SEED, MESSAGE, CONTEXT);
                let (alt_pk, _alt_sig) = sign_fixture::<$param>(ALT_SEED, MESSAGE, CONTEXT);
                let res = client.$try_method(
                    &bytes_n::<$pk_len>(&env, &alt_pk),
                    &bytes_from_slice(&env, MESSAGE),
                    &bytes_n::<$sig_len>(&env, &sig),
                    &bytes_from_slice(&env, CONTEXT),
                );
                assert!(res.is_err(), "wrong public key must fail host verification");
            }

            #[test]
            fn rejects_corrupted_signature() {
                let (env, client) = setup();
                let (pk, mut sig) = sign_fixture::<$param>(TEST_SEED, MESSAGE, CONTEXT);
                sig[0] ^= 0xff;
                let res = client.$try_method(
                    &bytes_n::<$pk_len>(&env, &pk),
                    &bytes_from_slice(&env, MESSAGE),
                    &bytes_n::<$sig_len>(&env, &sig),
                    &bytes_from_slice(&env, CONTEXT),
                );
                assert!(
                    res.is_err(),
                    "corrupted signature must fail host verification"
                );
            }

            #[test]
            fn rejects_oversized_context_over_255_bytes() {
                let (env, client) = setup();
                let (pk, sig) = sign_fixture::<$param>(TEST_SEED, MESSAGE, CONTEXT);
                let overlong_ctx = [0xabu8; 256];
                let res = client.$try_method(
                    &bytes_n::<$pk_len>(&env, &pk),
                    &bytes_from_slice(&env, MESSAGE),
                    &bytes_n::<$sig_len>(&env, &sig),
                    &bytes_from_slice(&env, &overlong_ctx),
                );
                assert!(res.is_err(), "context > 255 bytes must be rejected by host");
            }
        }
    };
}

cap87_suite!(ml_dsa_44, MlDsa44, verify_44, try_verify_44, 1312, 2420);
cap87_suite!(ml_dsa_65, MlDsa65, verify_65, try_verify_65, 1952, 3309);
cap87_suite!(ml_dsa_87, MlDsa87, verify_87, try_verify_87, 2592, 4627);
