//! Soroban argument builder tests: 128-bit, 256-bit, Void, Duration and
//! Timepoint (issue #488), Bytes and Address (issue #427), and Vec and Map
//! (issue #428) simulation arguments, plus the operation-list validation that
//! refuses an empty transaction envelope (issue #764).
//!
//! Every encoding test round-trips through `TransactionEnvelope::from_xdr_base64`
//! so a passing assertion proves the argument survived as real XDR, not just
//! that a string was produced.

use canary_soroban::{
    build_create_contract_v2_transaction_envelope, build_invoke_transaction_envelope,
    build_upload_wasm_transaction_envelope, BuilderError, ContractExecutableInput,
    ContractIdPreimageInput, CreateContractV2Spec, InvocationSpec, OperationBuilder, ScValInput,
    UploadWasmSpec, ValidationError, MAX_ARG_DEPTH,
};
use stellar_strkey::{
    ed25519::{MuxedAccount as StrkeyMuxedAccount, PublicKey as StrkeyPublicKey},
    Contract as StrkeyContract, MuxedContract as StrkeyMuxedContract,
};
use stellar_xdr::{
    AccountId, BumpSequenceOp, ContractExecutable, ContractId, ContractIdPreimage,
    ContractIdPreimageFromAddress, Duration, Hash, HostFunction, Int128Parts, Int256Parts, Limits,
    MuxedContract, MuxedEd25519Account, Operation, OperationBody, PublicKey, ReadXdr, ScAddress,
    ScBytes, ScMap, ScMapEntry, ScVal, ScVec, SequenceNumber, TimePoint, TransactionEnvelope,
    UInt128Parts, UInt256Parts, Uint256,
};

/// A well-formed but arbitrary account/contract pair (all-zero payload bytes)
/// that only needs to satisfy strkey decoding; nothing here touches a network.
fn spec_with(args: Vec<ScValInput>) -> InvocationSpec {
    InvocationSpec {
        // `Strkey*::to_string` returns a heapless string; the second
        // `to_string` converts it to a standard `String`.
        source_account: StrkeyPublicKey([0u8; 32]).to_string().to_string(),
        contract_id: StrkeyContract([0u8; 32]).to_string().to_string(),
        function_name: "hello".to_string(),
        args,
        sequence_number: 1,
    }
}

/// Builds the envelope for `args`, decodes it back from base64 XDR, and
/// returns the invocation's `ScVal` arguments.
fn encode(args: Vec<ScValInput>) -> Vec<ScVal> {
    let base64 = build_invoke_transaction_envelope(&spec_with(args)).expect("builds");
    let envelope = TransactionEnvelope::from_xdr_base64(&base64, Limits::none())
        .expect("the built envelope must be valid XDR");
    let TransactionEnvelope::Tx(envelope) = envelope else {
        panic!("expected a transaction envelope");
    };
    let operation = envelope.tx.operations.first().expect("one operation");
    let OperationBody::InvokeHostFunction(invoke) = &operation.body else {
        panic!("expected an invoke host function operation");
    };
    let HostFunction::InvokeContract(invoke_args) = &invoke.host_function else {
        panic!("expected an invoke contract host function");
    };
    invoke_args.args.to_vec()
}

/// Builds an envelope for `args` and returns the builder error.
fn build_err(args: Vec<ScValInput>) -> BuilderError {
    build_invoke_transaction_envelope(&spec_with(args)).unwrap_err()
}

/// A placeholder operation that is valid XDR but says nothing about the
/// builder's argument encoding; only the operation list is under test.
fn bump_sequence(to: i64) -> Operation {
    Operation {
        source_account: None,
        body: OperationBody::BumpSequence(BumpSequenceOp {
            bump_to: SequenceNumber(to),
        }),
    }
}

/// An operation builder that has been given no operations cannot produce a
/// transaction: encoding the empty list would yield an envelope with zero
/// operations, which simulation and execution must never receive. The error
/// must be the explicit validation variant and name the requirement.
#[test]
fn an_empty_operation_builder_is_rejected_with_empty_operations() {
    let builder = OperationBuilder::new();
    assert!(builder.is_empty(), "a new builder starts empty");

    let error = builder
        .build()
        .expect_err("an empty operation list must not build a transaction");
    assert_eq!(error, ValidationError::EmptyOperations);
    assert!(
        matches!(
            BuilderError::from(error),
            BuilderError::Validation(ValidationError::EmptyOperations)
        ),
        "the envelope builder must surface the same validation failure"
    );

    let message = error.to_string();
    assert!(
        message.contains("at least one operation"),
        "the diagnostic must name the missing operation requirement, got {message:?}"
    );
}

/// The non-empty path still hands back exactly the operations it was given,
/// in order, so the validation above is not rejecting valid transactions.
#[test]
fn a_non_empty_operation_builder_returns_its_operations_in_order() {
    let operations = OperationBuilder::new()
        .with_operation(bump_sequence(1))
        .with_operation(bump_sequence(2))
        .build()
        .expect("a builder with operations builds");

    assert_eq!(operations.len(), 2);
    assert_eq!(
        operations[0].body,
        OperationBody::BumpSequence(BumpSequenceOp {
            bump_to: SequenceNumber(1)
        })
    );
    assert_eq!(
        operations[1].body,
        OperationBody::BumpSequence(BumpSequenceOp {
            bump_to: SequenceNumber(2)
        })
    );
}

#[test]
fn encodes_128_bit_boundaries_and_hex_forms() {
    let values = encode(vec![
        // i128::MAX and i128::MIN in decimal, plus -1 and their hex forms.
        ScValInput::I128("170141183460469231731687303715884105727".to_string()),
        ScValInput::I128("-170141183460469231731687303715884105728".to_string()),
        ScValInput::I128("-1".to_string()),
        ScValInput::I128("0x7fffffffffffffffffffffffffffffff".to_string()),
        ScValInput::I128("-0x80000000000000000000000000000000".to_string()),
        // u128::MAX, zero, and hex forms (lower- and upper-case prefix).
        ScValInput::U128("340282366920938463463374607431768211455".to_string()),
        ScValInput::U128("0".to_string()),
        ScValInput::U128("0xffffffffffffffffffffffffffffffff".to_string()),
        ScValInput::U128("0XFF".to_string()),
    ]);

    assert_eq!(
        values,
        vec![
            ScVal::I128(Int128Parts {
                hi: i64::MAX,
                lo: u64::MAX,
            }),
            ScVal::I128(Int128Parts {
                hi: i64::MIN,
                lo: 0,
            }),
            ScVal::I128(Int128Parts {
                hi: -1,
                lo: u64::MAX
            }),
            ScVal::I128(Int128Parts {
                hi: i64::MAX,
                lo: u64::MAX,
            }),
            ScVal::I128(Int128Parts {
                hi: i64::MIN,
                lo: 0,
            }),
            ScVal::U128(UInt128Parts {
                hi: u64::MAX,
                lo: u64::MAX,
            }),
            ScVal::U128(UInt128Parts { hi: 0, lo: 0 }),
            ScVal::U128(UInt128Parts {
                hi: u64::MAX,
                lo: u64::MAX,
            }),
            ScVal::U128(UInt128Parts { hi: 0, lo: 0xff }),
        ]
    );
}

#[test]
fn encodes_128_bit_values_without_loss_of_precision() {
    let values = encode(vec![
        ScValInput::I128("123456789012345678901234567890".to_string()),
        ScValInput::I128("-123456789012345678901234567890".to_string()),
        ScValInput::U128("340282366920938463463374607431768211454".to_string()),
    ]);

    // Reconstruct each value from its two 64-bit halves: the high half is an
    // arithmetic shift, so this is an independent check of the split.
    let ScVal::I128(first) = &values[0] else {
        panic!("expected an i128");
    };
    let reconstructed = ((first.hi as i128) << 64) | (first.lo as i128);
    assert_eq!(reconstructed, 123456789012345678901234567890_i128);

    let ScVal::I128(second) = &values[1] else {
        panic!("expected an i128");
    };
    let reconstructed = ((second.hi as i128) << 64) | (second.lo as i128);
    assert_eq!(reconstructed, -123456789012345678901234567890_i128);

    let ScVal::U128(third) = &values[2] else {
        panic!("expected a u128");
    };
    let reconstructed = ((third.hi as u128) << 64) | u128::from(third.lo);
    assert_eq!(reconstructed, u128::MAX - 1);
}

#[test]
fn encodes_256_bit_boundaries_and_hex_forms() {
    let values = encode(vec![
        // u256::MAX (2^256 - 1) in decimal and hex.
        ScValInput::U256(
            "115792089237316195423570985008687907853269984665640564039457584007913129639935"
                .to_string(),
        ),
        ScValInput::U256(format!("0x{}", "f".repeat(64))),
        ScValInput::U256("0".to_string()),
        // i256::MAX (2^255 - 1) and i256::MIN (-2^255) in decimal and hex.
        ScValInput::I256(
            "57896044618658097711785492504343953926634992332820282019728792003956564819967"
                .to_string(),
        ),
        ScValInput::I256(
            "-57896044618658097711785492504343953926634992332820282019728792003956564819968"
                .to_string(),
        ),
        ScValInput::I256(format!("-0x8{}", "0".repeat(63))),
        ScValInput::I256("-1".to_string()),
    ]);

    assert_eq!(
        values,
        vec![
            ScVal::U256(UInt256Parts {
                hi_hi: u64::MAX,
                hi_lo: u64::MAX,
                lo_hi: u64::MAX,
                lo_lo: u64::MAX,
            }),
            ScVal::U256(UInt256Parts {
                hi_hi: u64::MAX,
                hi_lo: u64::MAX,
                lo_hi: u64::MAX,
                lo_lo: u64::MAX,
            }),
            ScVal::U256(UInt256Parts {
                hi_hi: 0,
                hi_lo: 0,
                lo_hi: 0,
                lo_lo: 0,
            }),
            ScVal::I256(Int256Parts {
                hi_hi: i64::MAX,
                hi_lo: u64::MAX,
                lo_hi: u64::MAX,
                lo_lo: u64::MAX,
            }),
            ScVal::I256(Int256Parts {
                hi_hi: i64::MIN,
                hi_lo: 0,
                lo_hi: 0,
                lo_lo: 0,
            }),
            ScVal::I256(Int256Parts {
                hi_hi: i64::MIN,
                hi_lo: 0,
                lo_hi: 0,
                lo_lo: 0,
            }),
            ScVal::I256(Int256Parts {
                hi_hi: -1,
                hi_lo: u64::MAX,
                lo_hi: u64::MAX,
                lo_lo: u64::MAX,
            }),
        ]
    );
}

#[test]
fn encodes_256_bit_values_across_word_boundaries() {
    let values = encode(vec![
        // 2^96 + 1: crosses from the lowest word into the third word.
        ScValInput::U256("79228162514264337593543950337".to_string()),
        // 2^128 + 5: lands in the high word pair.
        ScValInput::I256("340282366920938463463374607431768211461".to_string()),
        // Hex crossing a word boundary: 2^64 + 1.
        ScValInput::U256("0x10000000000000001".to_string()),
    ]);

    assert_eq!(
        values,
        vec![
            ScVal::U256(UInt256Parts {
                hi_hi: 0,
                hi_lo: 0,
                lo_hi: 1 << 32,
                lo_lo: 1,
            }),
            ScVal::I256(Int256Parts {
                hi_hi: 0,
                hi_lo: 1,
                lo_hi: 0,
                lo_lo: 5,
            }),
            ScVal::U256(UInt256Parts {
                hi_hi: 0,
                hi_lo: 0,
                lo_hi: 1,
                lo_lo: 1,
            }),
        ]
    );
}

#[test]
fn encodes_void_duration_and_timepoint_arguments() {
    let values = encode(vec![
        ScValInput::Void,
        ScValInput::Duration(0),
        ScValInput::Duration(300),
        ScValInput::Duration(u64::MAX),
        ScValInput::Timepoint(1_700_000_000),
        ScValInput::Timepoint(u64::MAX),
    ]);

    assert_eq!(
        values,
        vec![
            ScVal::Void,
            ScVal::Duration(Duration(0)),
            ScVal::Duration(Duration(300)),
            ScVal::Duration(Duration(u64::MAX)),
            ScVal::Timepoint(TimePoint(1_700_000_000)),
            ScVal::Timepoint(TimePoint(u64::MAX)),
        ]
    );
}

#[test]
fn encodes_a_single_envelope_mixing_every_new_argument_type() {
    let values = encode(vec![
        ScValInput::I128("-42".to_string()),
        ScValInput::U128("42".to_string()),
        ScValInput::I256("-42".to_string()),
        ScValInput::U256("42".to_string()),
        ScValInput::Void,
        ScValInput::Duration(60),
        ScValInput::Timepoint(1_700_000_000),
    ]);

    assert_eq!(
        values,
        vec![
            ScVal::I128(Int128Parts {
                hi: -1,
                lo: u64::MAX - 41
            }),
            ScVal::U128(UInt128Parts { hi: 0, lo: 42 }),
            ScVal::I256(Int256Parts {
                hi_hi: -1,
                hi_lo: u64::MAX,
                lo_hi: u64::MAX,
                lo_lo: u64::MAX - 41,
            }),
            ScVal::U256(UInt256Parts {
                hi_hi: 0,
                hi_lo: 0,
                lo_hi: 0,
                lo_lo: 42,
            }),
            ScVal::Void,
            ScVal::Duration(Duration(60)),
            ScVal::Timepoint(TimePoint(1_700_000_000)),
        ]
    );
}

#[test]
fn rejects_256_bit_strings_exceeding_the_integer_bounds_with_integer_overflow() {
    // 2^256 in decimal: one past u256::MAX.
    let err = build_err(vec![ScValInput::U256(
        "115792089237316195423570985008687907853269984665640564039457584007913129639936"
            .to_string(),
    )]);
    match err {
        BuilderError::IntegerOverflowError { value, bits } => {
            assert_eq!(
                value,
                "115792089237316195423570985008687907853269984665640564039457584007913129639936"
            );
            assert_eq!(bits, 256);
        }
        other => panic!("expected IntegerOverflowError, got {other:?}"),
    }

    // The same boundary in hex (65 hex digits = 260 bits).
    let err = build_err(vec![ScValInput::U256(format!("0x1{}", "0".repeat(64)))]);
    assert!(matches!(
        err,
        BuilderError::IntegerOverflowError { bits: 256, .. }
    ));

    // Positive i256 above i256::MAX (2^255).
    let err = build_err(vec![ScValInput::I256(
        "57896044618658097711785492504343953926634992332820282019728792003956564819968".to_string(),
    )]);
    assert!(matches!(
        err,
        BuilderError::IntegerOverflowError { bits: 256, .. }
    ));

    // Negative i256 below i256::MIN (-2^255 - 1).
    let err = build_err(vec![ScValInput::I256(
        "-57896044618658097711785492504343953926634992332820282019728792003956564819969"
            .to_string(),
    )]);
    assert!(matches!(
        err,
        BuilderError::IntegerOverflowError { bits: 256, .. }
    ));

    // A decimal magnitude too wide to accumulate into 256 bits at all.
    let err = build_err(vec![ScValInput::U256("9".repeat(78))]);
    assert!(matches!(
        err,
        BuilderError::IntegerOverflowError { bits: 256, .. }
    ));
}

#[test]
fn rejects_128_bit_strings_exceeding_the_integer_bounds_with_integer_overflow() {
    // 2^127 as i128: one past i128::MAX.
    let err = build_err(vec![ScValInput::I128(
        "170141183460469231731687303715884105728".to_string(),
    )]);
    assert!(matches!(
        err,
        BuilderError::IntegerOverflowError { bits: 128, .. }
    ));

    // -(2^127) - 1: one below i128::MIN.
    let err = build_err(vec![ScValInput::I128(
        "-170141183460469231731687303715884105729".to_string(),
    )]);
    assert!(matches!(
        err,
        BuilderError::IntegerOverflowError { bits: 128, .. }
    ));

    // 2^128 as u128: one past u128::MAX.
    let err = build_err(vec![ScValInput::U128(
        "340282366920938463463374607431768211456".to_string(),
    )]);
    assert!(matches!(
        err,
        BuilderError::IntegerOverflowError { bits: 128, .. }
    ));

    // A negative magnitude wider than u128 can hold at all.
    let err = build_err(vec![ScValInput::I128(
        "-9999999999999999999999999999999999999999".to_string(),
    )]);
    assert!(matches!(
        err,
        BuilderError::IntegerOverflowError { bits: 128, .. }
    ));
}

#[test]
fn rejects_malformed_integer_strings_with_invalid_argument() {
    for bad in ["", "abc", "12.5", "0x", "0xgg", "1x9", "0b101"] {
        let err = build_err(vec![ScValInput::U256(bad.to_string())]);
        match &err {
            BuilderError::InvalidArgument(message) => {
                assert!(message.contains(bad), "message {message:?} names {bad:?}");
            }
            other => panic!("{bad:?} should be InvalidArgument, got {other:?}"),
        }
    }

    for bad in ["", "abc", "12.5", "0x", "0xgg"] {
        let err = build_err(vec![ScValInput::I128(bad.to_string())]);
        assert!(
            matches!(err, BuilderError::InvalidArgument(_)),
            "{bad:?} should be InvalidArgument, got {err:?}"
        );
    }
}

#[test]
fn rejects_negative_values_for_unsigned_integer_kinds() {
    let err = build_err(vec![ScValInput::U128("-1".to_string())]);
    match &err {
        BuilderError::InvalidArgument(message) => assert!(message.contains("must not be negative")),
        other => panic!("expected InvalidArgument, got {other:?}"),
    }

    let err = build_err(vec![ScValInput::U256("-1".to_string())]);
    match &err {
        BuilderError::InvalidArgument(message) => assert!(message.contains("must not be negative")),
        other => panic!("expected InvalidArgument, got {other:?}"),
    }
}

fn account_strkey(byte: u8) -> String {
    StrkeyPublicKey([byte; 32]).to_string().to_string()
}

fn contract_strkey(byte: u8) -> String {
    StrkeyContract([byte; 32]).to_string().to_string()
}

fn conversion_message(error: BuilderError) -> String {
    match error {
        BuilderError::ArgumentConversionError { reason, .. } => reason,
        other => panic!("expected ArgumentConversionError, got {other:?}"),
    }
}

#[test]
fn encodes_an_account_address() {
    let values = encode(vec![ScValInput::Address(account_strkey(7))]);
    assert_eq!(
        values,
        vec![ScVal::Address(ScAddress::Account(AccountId(
            PublicKey::PublicKeyTypeEd25519(Uint256([7; 32]))
        )))]
    );
}

#[test]
fn encodes_a_contract_address() {
    let values = encode(vec![ScValInput::Address(contract_strkey(9))]);
    assert_eq!(
        values,
        vec![ScVal::Address(ScAddress::Contract(ContractId(Hash(
            [9; 32]
        ))))]
    );
}

#[test]
fn encodes_a_muxed_account_address() {
    let muxed = StrkeyMuxedAccount {
        ed25519: [5; 32],
        id: 42,
    }
    .to_string()
    .to_string();
    let values = encode(vec![ScValInput::Address(muxed)]);
    assert_eq!(
        values,
        vec![ScVal::Address(ScAddress::MuxedAccount(
            MuxedEd25519Account {
                id: 42,
                ed25519: Uint256([5; 32]),
            }
        ))]
    );
}

#[test]
fn rejects_an_m_address_with_a_bad_checksum() {
    let mut address = StrkeyMuxedAccount {
        ed25519: [5; 32],
        id: 42,
    }
    .to_string()
    .to_string();
    let last = address.pop().unwrap();
    address.push(if last == 'A' { 'B' } else { 'A' });
    let message = conversion_message(build_err(vec![ScValInput::Address(address)]));
    assert!(message.contains("not a valid address"), "{message}");
}

#[test]
fn encodes_muxed_account_id_boundaries_and_nested_collections() {
    for id in [0_u64, u64::MAX] {
        let muxed = StrkeyMuxedAccount {
            ed25519: [0xab; 32],
            id,
        }
        .to_string()
        .to_string();
        let values = encode(vec![
            ScValInput::Address(muxed.clone()),
            ScValInput::Vec(vec![ScValInput::Address(muxed.clone())]),
            ScValInput::Map(vec![(ScValInput::Address(muxed), ScValInput::U32(1))]),
        ]);
        let expected = ScVal::Address(ScAddress::MuxedAccount(MuxedEd25519Account {
            id,
            ed25519: Uint256([0xab; 32]),
        }));
        assert_eq!(values[0], expected);
        assert_eq!(
            values[1],
            ScVal::Vec(Some(ScVec(vec![expected.clone()].try_into().unwrap())))
        );
        assert_eq!(
            values[2],
            ScVal::Map(Some(ScMap(
                vec![ScMapEntry {
                    key: expected,
                    val: ScVal::U32(1),
                }]
                .try_into()
                .unwrap()
            )))
        );
    }
}

#[test]
fn duplicate_muxed_address_map_keys_are_rejected_with_the_key_description() {
    let muxed = StrkeyMuxedAccount {
        ed25519: [9; 32],
        id: 12345,
    }
    .to_string()
    .to_string();
    let err = build_err(vec![ScValInput::Map(vec![
        (ScValInput::Address(muxed.clone()), ScValInput::U32(1)),
        (ScValInput::Address(muxed.clone()), ScValInput::U32(2)),
    ])]);
    match &err {
        BuilderError::DuplicateMapKey { key } => {
            assert!(key.contains(&muxed), "{key}");
        }
        other => panic!("expected DuplicateMapKey, got {other:?}"),
    }
}

#[test]
fn rejects_truncated_and_corrupted_m_addresses() {
    let valid = StrkeyMuxedAccount {
        ed25519: [5; 32],
        id: 42,
    }
    .to_string()
    .to_string();
    let truncated = &valid[..valid.len() - 4];
    let mut corrupted_prefix = valid.clone();
    corrupted_prefix.replace_range(1..2, if &valid[1..2] == "A" { "B" } else { "A" });

    for bad in [truncated, corrupted_prefix.as_str(), "MAAAAAAA"] {
        let err = build_err(vec![ScValInput::Address(bad.to_string())]);
        assert!(
            matches!(
                err,
                BuilderError::ArgumentConversionError {
                    kind: "address",
                    ..
                }
            ),
            "{bad:?}: expected address ArgumentConversionError, got {err:?}"
        );
    }
}

#[test]
fn rejects_a_g_address_with_a_bad_checksum() {
    let mut address = account_strkey(7);
    let last = address.pop().unwrap();
    address.push(if last == 'A' { 'B' } else { 'A' });
    let message = conversion_message(build_err(vec![ScValInput::Address(address)]));
    assert!(message.contains("not a valid address"), "{message}");
}

/// Distinct bytes, so a reordered or truncated contract ID cannot compare equal.
fn distinct_contract_id() -> [u8; 32] {
    std::array::from_fn(|index| index as u8 + 1)
}

fn muxed_contract_strkey(contract_id: [u8; 32], id: u64) -> String {
    StrkeyMuxedContract { contract_id, id }
        .to_string()
        .to_string()
}

#[test]
fn encodes_a_muxed_contract_address_across_the_id_range() {
    let contract_id = distinct_contract_id();
    for id in [0, 42, u64::MAX] {
        let address = muxed_contract_strkey(contract_id, id);
        assert!(address.starts_with('W'), "{address}");
        assert_eq!(
            encode(vec![ScValInput::Address(address)]),
            vec![ScVal::Address(ScAddress::MuxedContract(MuxedContract {
                id,
                contract_id: ContractId(Hash(contract_id)),
            }))],
            "muxed id {id}"
        );
    }
}

#[test]
fn encodes_a_muxed_contract_address_inside_vec_and_map() {
    let contract_id = distinct_contract_id();
    let input = ScValInput::Address(muxed_contract_strkey(contract_id, 7));
    let expected = ScVal::Address(ScAddress::MuxedContract(MuxedContract {
        id: 7,
        contract_id: ContractId(Hash(contract_id)),
    }));
    let values = encode(vec![
        ScValInput::Vec(vec![input.clone()]),
        ScValInput::Map(vec![(input, ScValInput::U32(1))]),
    ]);
    assert_eq!(
        values,
        vec![
            ScVal::Vec(Some(ScVec(vec![expected.clone()].try_into().unwrap()))),
            ScVal::Map(Some(ScMap(
                vec![ScMapEntry {
                    key: expected,
                    val: ScVal::U32(1),
                }]
                .try_into()
                .unwrap()
            ))),
        ]
    );
}

#[test]
fn rejects_a_w_address_with_a_bad_checksum() {
    let valid = muxed_contract_strkey(distinct_contract_id(), 42);
    // Corrupt a character in the middle of the payload: the string stays
    // well-formed base32 of the right length, so only the checksum is wrong.
    let mut corrupted = valid.into_bytes();
    corrupted[20] = if corrupted[20] == b'A' { b'B' } else { b'A' };
    let corrupted = String::from_utf8(corrupted).unwrap();
    let message = conversion_message(build_err(vec![ScValInput::Address(corrupted)]));
    assert!(message.contains("not a valid address"), "{message}");
}

#[test]
fn rejects_malformed_w_addresses() {
    let valid = muxed_contract_strkey(distinct_contract_id(), 42);
    let contract = contract_strkey(9);
    for bad in [
        "W".to_string(),
        "WABC".to_string(),
        valid[..valid.len() - 1].to_string(),
        format!("{valid}A"),
        valid.to_lowercase(),
        format!(" {valid}"),
        // Not base32.
        format!("{}1", &valid[..valid.len() - 1]),
        // A contract strkey relabelled as a muxed contract.
        format!("W{}", &contract[1..]),
    ] {
        let message = conversion_message(build_err(vec![ScValInput::Address(bad.clone())]));
        assert!(
            message.contains("not a valid address"),
            "{bad:?}: {message}"
        );
    }
}

/// A seed is recognised by its prefix before any strkey decoding, so the
/// `W...` support must not change how one is reported.
#[test]
fn address_diagnostics_name_w_addresses_without_echoing_a_seed() {
    let seed = format!("S{}", "B".repeat(68));
    let message = conversion_message(build_err(vec![ScValInput::Address(seed.clone())]));
    assert!(!message.contains(&seed), "the seed must not be echoed");
    assert!(message.contains("W... muxed contract"), "{message}");
}

#[test]
fn rejects_malformed_and_wrong_kind_addresses() {
    for bad in ["", "G", "M", "not-an-address", "CABC", "MABC", "gaaaa"] {
        let err = build_err(vec![ScValInput::Address(bad.to_string())]);
        assert!(
            matches!(err, BuilderError::ArgumentConversionError { .. }),
            "{bad:?}: {err:?}"
        );
    }
}

#[test]
fn a_secret_seed_is_rejected_and_never_echoed() {
    let seed = format!("S{}", "B".repeat(55));
    let err = build_err(vec![ScValInput::Address(seed.clone())]);
    let message = conversion_message(err);
    assert!(!message.contains(&seed));
    assert!(message.contains("secret seed"));
}

#[test]
fn encodes_hex_bytes_with_either_prefix_case() {
    let values = encode(vec![
        ScValInput::Bytes("0xdeadBEEF".to_string()),
        ScValInput::Bytes("0X00ff".to_string()),
        ScValInput::Bytes("0x".to_string()),
    ]);
    let bytes = |data: &[u8]| ScVal::Bytes(ScBytes(data.to_vec().try_into().unwrap()));
    assert_eq!(
        values,
        vec![
            bytes(&[0xde, 0xad, 0xbe, 0xef]),
            bytes(&[0x00, 0xff]),
            bytes(&[])
        ]
    );
}

#[test]
fn encodes_base64_bytes_and_distinguishes_hex_by_prefix() {
    let values = encode(vec![
        ScValInput::Bytes("3q2+7w==".to_string()),
        // Valid in both alphabets; without `0x` it is base64.
        ScValInput::Bytes("abcd".to_string()),
        ScValInput::Bytes(String::new()),
    ]);
    let bytes = |data: &[u8]| ScVal::Bytes(ScBytes(data.to_vec().try_into().unwrap()));
    assert_eq!(
        values,
        vec![
            bytes(&[0xde, 0xad, 0xbe, 0xef]),
            bytes(&[0x69, 0xb7, 0x1d]),
            bytes(&[]),
        ]
    );
}

#[test]
fn rejects_malformed_bytes() {
    for bad in [
        "0xzz",
        "0xabc",
        "3q2+7w=",
        "3q2+7w===",
        "3q2+7w==x",
        "3q2+7x==",
        "a b c d",
    ] {
        let err = build_err(vec![ScValInput::Bytes(bad.to_string())]);
        assert!(
            matches!(err, BuilderError::ArgumentConversionError { .. }),
            "{bad:?}: {err:?}"
        );
    }
}

#[test]
fn encodes_nested_vectors() {
    let values = encode(vec![ScValInput::Vec(vec![
        ScValInput::U32(1),
        ScValInput::Vec(vec![
            ScValInput::Bool(true),
            ScValInput::Symbol("x".to_string()),
        ]),
        ScValInput::Vec(vec![]),
    ])]);
    let ScVal::Vec(Some(ScVec(outer))) = &values[0] else {
        panic!("expected a vec");
    };
    assert_eq!(outer.len(), 3);
    assert_eq!(outer[0], ScVal::U32(1));
    let ScVal::Vec(Some(ScVec(inner))) = &outer[1] else {
        panic!("expected a nested vec");
    };
    assert_eq!(inner[0], ScVal::Bool(true));
    assert_eq!(
        outer[2],
        ScVal::Vec(Some(ScVec(vec![].try_into().unwrap())))
    );
}

#[test]
fn map_entries_are_sorted_by_key() {
    let values = encode(vec![ScValInput::Map(vec![
        (ScValInput::U32(3), ScValInput::Symbol("c".to_string())),
        (ScValInput::U32(1), ScValInput::Symbol("a".to_string())),
        (ScValInput::U32(2), ScValInput::Symbol("b".to_string())),
    ])]);
    let ScVal::Map(Some(ScMap(entries))) = &values[0] else {
        panic!("expected a map");
    };
    let keys: Vec<&ScVal> = entries.iter().map(|ScMapEntry { key, .. }| key).collect();
    assert_eq!(keys, [&ScVal::U32(1), &ScVal::U32(2), &ScVal::U32(3)]);
}

#[test]
fn input_order_does_not_change_the_encoding() {
    let one = vec![
        (ScValInput::Symbol("b".to_string()), ScValInput::U32(2)),
        (ScValInput::Symbol("a".to_string()), ScValInput::U32(1)),
    ];
    let mut two = one.clone();
    two.reverse();
    assert_eq!(
        encode(vec![ScValInput::Map(one)]),
        encode(vec![ScValInput::Map(two)])
    );
}

#[test]
fn duplicate_u32_map_keys_are_rejected_with_the_key_description() {
    let err = build_err(vec![ScValInput::Map(vec![
        (ScValInput::U32(7), ScValInput::U32(1)),
        (ScValInput::U32(7), ScValInput::U32(2)),
    ])]);
    match &err {
        BuilderError::DuplicateMapKey { key } => {
            assert!(key.contains("U32") && key.contains('7'), "{key}");
        }
        other => panic!("expected DuplicateMapKey, got {other:?}"),
    }
    let message = err.to_string();
    assert!(message.contains("duplicate key"), "{message}");
    assert!(message.contains('7'), "{message}");
}

#[test]
fn duplicate_symbol_map_keys_are_rejected_with_the_key_description() {
    let err = build_err(vec![ScValInput::Map(vec![
        (ScValInput::Symbol("dup".to_string()), ScValInput::U32(1)),
        (ScValInput::Symbol("dup".to_string()), ScValInput::U32(2)),
    ])]);
    match &err {
        BuilderError::DuplicateMapKey { key } => {
            assert!(key.contains("Symbol") && key.contains("dup"), "{key}");
        }
        other => panic!("expected DuplicateMapKey, got {other:?}"),
    }
    assert!(err.to_string().contains("dup"), "{err}");
}

#[test]
fn duplicate_address_map_keys_are_rejected_with_the_key_description() {
    let address = contract_strkey(7);
    let err = build_err(vec![ScValInput::Map(vec![
        (ScValInput::Address(address.clone()), ScValInput::U32(1)),
        (ScValInput::Address(address.clone()), ScValInput::U32(2)),
    ])]);
    match &err {
        BuilderError::DuplicateMapKey { key } => {
            assert!(key.contains(&address), "{key}");
        }
        other => panic!("expected DuplicateMapKey, got {other:?}"),
    }
    let message = err.to_string();
    assert!(message.contains("duplicate key"), "{message}");
    assert!(message.contains(&address), "{message}");
}

#[test]
fn maps_may_hold_vectors_and_maps() {
    let values = encode(vec![ScValInput::Map(vec![(
        ScValInput::Symbol("list".to_string()),
        ScValInput::Vec(vec![ScValInput::Map(vec![(
            ScValInput::U32(1),
            ScValInput::Address(contract_strkey(1)),
        )])]),
    )])]);
    assert!(matches!(values[0], ScVal::Map(Some(_))));
}

fn nested_vec(levels: usize) -> ScValInput {
    let mut value = ScValInput::U32(0);
    for _ in 0..levels {
        value = ScValInput::Vec(vec![value]);
    }
    value
}

#[test]
fn depth_of_exactly_the_limit_is_accepted() {
    assert_eq!(encode(vec![nested_vec(MAX_ARG_DEPTH)]).len(), 1);
}

#[test]
fn depth_over_the_limit_is_rejected_for_vec_and_map() {
    let err = build_err(vec![nested_vec(MAX_ARG_DEPTH + 1)]);
    assert!(
        matches!(err, BuilderError::RecursionDepthExceeded { limit: 8 }),
        "{err:?}"
    );

    let mut map = ScValInput::U32(0);
    for _ in 0..=MAX_ARG_DEPTH {
        map = ScValInput::Map(vec![(ScValInput::U32(0), map)]);
    }
    assert!(matches!(
        build_err(vec![map]),
        BuilderError::RecursionDepthExceeded { .. }
    ));
}

#[test]
fn a_deeply_nested_input_does_not_overflow_the_stack() {
    // Far past the limit: the depth check must stop the recursion early.
    let err = build_err(vec![nested_vec(50)]);
    assert!(matches!(err, BuilderError::RecursionDepthExceeded { .. }));
}

#[test]
fn cap87_ml_dsa_byte_arguments_encode_and_roundtrip_as_xdr() {
    let cases = [
        ("ml_dsa_44_verify", 1312usize, 2420usize, 0usize),
        ("ml_dsa_65_verify", 1952usize, 3309usize, 21usize),
        ("ml_dsa_87_verify", 2592usize, 4627usize, 255usize),
    ];

    for (fn_name, pk_len, sig_len, ctx_len) in cases {
        let pk_hex = format!("0x{}", "11".repeat(pk_len));
        let msg_hex = format!("0x{}", "22".repeat(52));
        let sig_hex = format!("0x{}", "33".repeat(sig_len));
        let ctx_hex = format!("0x{}", "ab".repeat(ctx_len));

        let mut spec = spec_with(vec![
            ScValInput::Bytes(pk_hex),
            ScValInput::Bytes(msg_hex),
            ScValInput::Bytes(sig_hex),
            ScValInput::Bytes(ctx_hex),
        ]);
        spec.function_name = fn_name.to_string();

        let base64 = build_invoke_transaction_envelope(&spec)
            .unwrap_or_else(|e| panic!("{fn_name} should build: {e}"));
        let envelope = TransactionEnvelope::from_xdr_base64(&base64, Limits::none())
            .expect("the built envelope must decode as valid XDR");
        let TransactionEnvelope::Tx(envelope) = envelope else {
            panic!("expected a transaction envelope");
        };
        let OperationBody::InvokeHostFunction(invoke) = &envelope.tx.operations[0].body else {
            panic!("expected InvokeHostFunction");
        };
        let HostFunction::InvokeContract(invoke_args) = &invoke.host_function else {
            panic!("expected InvokeContract");
        };
        assert_eq!(invoke_args.function_name.to_string(), fn_name);
        assert_eq!(invoke_args.args.len(), 4);
        assert_eq!(
            invoke_args.args[0],
            ScVal::Bytes(ScBytes(vec![0x11u8; pk_len].try_into().unwrap()))
        );
        assert_eq!(
            invoke_args.args[1],
            ScVal::Bytes(ScBytes(vec![0x22u8; 52].try_into().unwrap()))
        );
        assert_eq!(
            invoke_args.args[2],
            ScVal::Bytes(ScBytes(vec![0x33u8; sig_len].try_into().unwrap()))
        );
        assert_eq!(
            invoke_args.args[3],
            ScVal::Bytes(ScBytes(vec![0xabu8; ctx_len].try_into().unwrap()))
        );
    }
}

#[test]
fn symbol_arguments_enforce_the_32_byte_limit_at_the_top_level() {
    let at_limit = "a".repeat(32);
    let values = encode(vec![ScValInput::Symbol(at_limit.clone())]);
    let ScVal::Symbol(symbol) = &values[0] else {
        panic!("expected a symbol");
    };
    assert_eq!(symbol.to_string(), at_limit);

    let over_limit = "a".repeat(33);
    let error = build_err(vec![ScValInput::Symbol(over_limit)]);
    assert!(
        matches!(error, BuilderError::InvalidArgument(_)),
        "a 33-byte symbol must be InvalidArgument, got {error:?}"
    );
}

#[test]
fn symbol_arguments_enforce_the_32_byte_limit_inside_vec_and_map() {
    let at_limit = "b".repeat(32);
    let values = encode(vec![
        ScValInput::Vec(vec![ScValInput::Symbol(at_limit.clone())]),
        ScValInput::Map(vec![(
            ScValInput::Symbol(at_limit.clone()),
            ScValInput::Symbol(at_limit.clone()),
        )]),
    ]);

    let ScVal::Vec(Some(ScVec(items))) = &values[0] else {
        panic!("expected a vec");
    };
    let ScVal::Symbol(symbol) = &items[0] else {
        panic!("expected a symbol inside the vec");
    };
    assert_eq!(symbol.to_string(), at_limit);

    let ScVal::Map(Some(ScMap(entries))) = &values[1] else {
        panic!("expected a map");
    };
    let (ScVal::Symbol(key), ScVal::Symbol(value)) = (&entries[0].key, &entries[0].val) else {
        panic!("expected symbol key and value in the map");
    };
    assert_eq!(key.to_string(), at_limit);
    assert_eq!(value.to_string(), at_limit);

    let over_limit = "b".repeat(33);
    for error in [
        build_err(vec![ScValInput::Vec(vec![ScValInput::Symbol(
            over_limit.clone(),
        )])]),
        build_err(vec![ScValInput::Map(vec![(
            ScValInput::Symbol(over_limit.clone()),
            ScValInput::U32(1),
        )])]),
        build_err(vec![ScValInput::Map(vec![(
            ScValInput::U32(1),
            ScValInput::Symbol(over_limit.clone()),
        )])]),
    ] {
        assert!(
            matches!(error, BuilderError::InvalidArgument(_)),
            "a 33-byte nested symbol must be InvalidArgument, got {error:?}"
        );
    }
}

#[test]
fn symbol_limit_counts_utf8_bytes_not_characters() {
    let at_limit = "\u{e9}".repeat(16);
    assert_eq!(at_limit.len(), 32);
    let values = encode(vec![ScValInput::Symbol(at_limit.clone())]);
    let ScVal::Symbol(symbol) = &values[0] else {
        panic!("expected a symbol");
    };
    assert_eq!(symbol.as_slice(), at_limit.as_bytes());
    assert_eq!(symbol.to_utf8_string().unwrap(), at_limit);

    let over_limit = "\u{e9}".repeat(17);
    assert_eq!(over_limit.len(), 34);
    let error = build_err(vec![ScValInput::Symbol(over_limit)]);
    assert!(
        matches!(error, BuilderError::InvalidArgument(_)),
        "a 34-byte symbol must be InvalidArgument, got {error:?}"
    );
}

#[test]
fn rejects_odd_length_hex_bytes() {
    for bad in ["0x0", "0xabc", "0Xabcde"] {
        let error = build_err(vec![ScValInput::Bytes(bad.to_string())]);
        match error {
            BuilderError::ArgumentConversionError { kind, ref reason } => {
                assert_eq!(kind, "bytes");
                assert!(
                    reason.contains("odd") || reason.contains("hex"),
                    "{bad:?}: {reason}"
                );
            }
            other => panic!("{bad:?}: expected ArgumentConversionError, got {other:?}"),
        }
    }
}

#[test]
fn rejects_malformed_hex_and_non_canonical_base64_bytes() {
    for bad in [
        "0x0g",
        "0xgg",
        "0Xz1",
        "3q2+7x==",
        "Zh==",
        "3q2+7w",
        "3q2+7w=",
        "3q2+7w===",
        "A===",
        "====",
        "3q2-7w==",
        "3q2+7w==x",
        "a b c d",
    ] {
        let error = build_err(vec![ScValInput::Bytes(bad.to_string())]);
        assert!(
            matches!(
                error,
                BuilderError::ArgumentConversionError { kind: "bytes", .. }
            ),
            "{bad:?}: expected bytes conversion error, got {error:?}"
        );
    }
}

#[test]
fn handles_256_bit_empty_sign_only_and_zero_sign_literals() {
    for bad in ["", "-", "+", "0x", "0X", "-0x", "0x-1", "--1", "0xgg"] {
        for error in [
            build_err(vec![ScValInput::I256(bad.to_string())]),
            build_err(vec![ScValInput::U256(bad.to_string())]),
        ] {
            assert!(
                matches!(error, BuilderError::InvalidArgument(_)),
                "{bad:?}: expected InvalidArgument, got {error:?}"
            );
        }
    }

    for bad in ["-0", "-1", "-0x1"] {
        let error = build_err(vec![ScValInput::U256(bad.to_string())]);
        match error {
            BuilderError::InvalidArgument(ref message) => {
                assert!(
                    message.contains("must not be negative"),
                    "{bad:?}: {message}"
                );
            }
            other => panic!("{bad:?}: expected InvalidArgument, got {other:?}"),
        }
    }

    let values = encode(vec![
        ScValInput::I256("-0".to_string()),
        ScValInput::I256("-0x0".to_string()),
    ]);
    assert_eq!(
        values,
        vec![
            ScVal::I256(Int256Parts {
                hi_hi: 0,
                hi_lo: 0,
                lo_hi: 0,
                lo_lo: 0,
            }),
            ScVal::I256(Int256Parts {
                hi_hi: 0,
                hi_lo: 0,
                lo_hi: 0,
                lo_lo: 0,
            }),
        ]
    );
}

#[test]
fn rejects_256_bit_values_one_past_the_signed_and_unsigned_bounds() {
    let i256_max = "57896044618658097711785492504343953926634992332820282019728792003956564819967";
    let i256_max_plus_one =
        "57896044618658097711785492504343953926634992332820282019728792003956564819968";
    let i256_min = "-57896044618658097711785492504343953926634992332820282019728792003956564819968";
    let i256_min_minus_one =
        "-57896044618658097711785492504343953926634992332820282019728792003956564819969";
    let u256_max = "115792089237316195423570985008687907853269984665640564039457584007913129639935";
    let u256_max_plus_one =
        "115792089237316195423570985008687907853269984665640564039457584007913129639936";

    let endpoints = encode(vec![
        ScValInput::I256(i256_max.to_string()),
        ScValInput::I256(i256_min.to_string()),
        ScValInput::U256(u256_max.to_string()),
    ]);
    assert!(matches!(endpoints[0], ScVal::I256(_)));
    assert!(matches!(endpoints[1], ScVal::I256(_)));
    assert!(matches!(endpoints[2], ScVal::U256(_)));

    for literal in [i256_max_plus_one, i256_min_minus_one] {
        let error = build_err(vec![ScValInput::I256(literal.to_string())]);
        assert!(
            matches!(error, BuilderError::IntegerOverflowError { bits: 256, .. }),
            "{literal}: expected 256-bit overflow, got {error:?}"
        );
    }
    let error = build_err(vec![ScValInput::I256(format!("0x8{}", "0".repeat(63)))]);
    assert!(
        matches!(error, BuilderError::IntegerOverflowError { bits: 256, .. }),
        "2^255 as I256 must overflow, got {error:?}"
    );
    let error = build_err(vec![ScValInput::I256(format!("-0x8{}1", "0".repeat(62)))]);
    assert!(
        matches!(error, BuilderError::IntegerOverflowError { bits: 256, .. }),
        "I256::MIN - 1 in hex must overflow, got {error:?}"
    );

    let error = build_err(vec![ScValInput::U256(u256_max_plus_one.to_string())]);
    assert!(
        matches!(error, BuilderError::IntegerOverflowError { bits: 256, .. }),
        "U256::MAX + 1 must overflow, got {error:?}"
    );
    let error = build_err(vec![ScValInput::U256(format!("0x1{}", "0".repeat(64)))]);
    assert!(
        matches!(error, BuilderError::IntegerOverflowError { bits: 256, .. }),
        "2^256 as U256 must overflow, got {error:?}"
    );
}

#[test]
fn builds_upload_contract_wasm_envelope_and_roundtrips() {
    let wasm = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
    let spec = UploadWasmSpec {
        source_account: account_strkey(1),
        wasm: wasm.clone(),
        sequence_number: 42,
    };

    let base64 = build_upload_wasm_transaction_envelope(&spec).expect("builds");
    let envelope = TransactionEnvelope::from_xdr_base64(&base64, Limits::none())
        .expect("the built envelope must decode as valid XDR");
    let TransactionEnvelope::Tx(envelope) = envelope else {
        panic!("expected a transaction envelope");
    };
    assert_eq!(envelope.tx.seq_num, SequenceNumber(42));
    let OperationBody::InvokeHostFunction(invoke) = &envelope.tx.operations[0].body else {
        panic!("expected InvokeHostFunction");
    };
    let HostFunction::UploadContractWasm(decoded_wasm) = &invoke.host_function else {
        panic!("expected UploadContractWasm");
    };
    assert_eq!(decoded_wasm.as_slice(), wasm.as_slice());
}

#[test]
fn rejects_empty_wasm_or_invalid_source_in_upload_wasm() {
    let empty_err = build_upload_wasm_transaction_envelope(&UploadWasmSpec {
        source_account: account_strkey(1),
        wasm: Vec::new(),
        sequence_number: 1,
    })
    .unwrap_err();
    assert!(matches!(empty_err, BuilderError::InvalidArgument(_)));

    let source_err = build_upload_wasm_transaction_envelope(&UploadWasmSpec {
        source_account: "not-a-strkey".to_string(),
        wasm: vec![0x00, 0x61, 0x73, 0x6d],
        sequence_number: 1,
    })
    .unwrap_err();
    assert!(matches!(
        source_err,
        BuilderError::InvalidSourceAccount { .. }
    ));
}

#[test]
fn builds_create_contract_v2_envelope_with_wasm_hash_and_constructor_args() {
    let spec = CreateContractV2Spec {
        source_account: account_strkey(1),
        preimage: ContractIdPreimageInput::Address {
            address: account_strkey(2),
            salt: format!("0x{}", "ab".repeat(32)),
        },
        executable: ContractExecutableInput::WasmHash("cd".repeat(32)),
        constructor_args: vec![ScValInput::U32(7), ScValInput::Bool(true)],
        sequence_number: 99,
    };

    let base64 = build_create_contract_v2_transaction_envelope(&spec).expect("builds");
    let envelope = TransactionEnvelope::from_xdr_base64(&base64, Limits::none())
        .expect("the built envelope must decode as valid XDR");
    let TransactionEnvelope::Tx(envelope) = envelope else {
        panic!("expected a transaction envelope");
    };
    assert_eq!(envelope.tx.seq_num, SequenceNumber(99));
    let OperationBody::InvokeHostFunction(invoke) = &envelope.tx.operations[0].body else {
        panic!("expected InvokeHostFunction");
    };
    let HostFunction::CreateContractV2(create_args) = &invoke.host_function else {
        panic!("expected CreateContractV2");
    };
    assert_eq!(
        create_args.contract_id_preimage,
        ContractIdPreimage::Address(ContractIdPreimageFromAddress {
            address: ScAddress::Account(AccountId(PublicKey::PublicKeyTypeEd25519(Uint256(
                [2; 32]
            )))),
            salt: Uint256([0xab; 32]),
        })
    );
    assert_eq!(
        create_args.executable,
        ContractExecutable::Wasm(Hash([0xcd; 32]))
    );
    assert_eq!(
        create_args.constructor_args.as_slice(),
        &[ScVal::U32(7), ScVal::Bool(true)]
    );
}

#[test]
fn builds_create_contract_v2_envelope_for_stellar_asset() {
    let spec = CreateContractV2Spec {
        source_account: account_strkey(1),
        preimage: ContractIdPreimageInput::Address {
            address: contract_strkey(3),
            salt: "00".repeat(32),
        },
        executable: ContractExecutableInput::StellarAsset,
        constructor_args: Vec::new(),
        sequence_number: 1,
    };

    let base64 = build_create_contract_v2_transaction_envelope(&spec).expect("builds");
    let envelope = TransactionEnvelope::from_xdr_base64(&base64, Limits::none())
        .expect("the built envelope must decode as valid XDR");
    let TransactionEnvelope::Tx(envelope) = envelope else {
        panic!("expected a transaction envelope");
    };
    let OperationBody::InvokeHostFunction(invoke) = &envelope.tx.operations[0].body else {
        panic!("expected InvokeHostFunction");
    };
    let HostFunction::CreateContractV2(create_args) = &invoke.host_function else {
        panic!("expected CreateContractV2");
    };
    assert_eq!(create_args.executable, ContractExecutable::StellarAsset);
    assert!(create_args.constructor_args.is_empty());
}

#[test]
fn rejects_invalid_create_contract_v2_inputs() {
    let bad_salt = build_create_contract_v2_transaction_envelope(&CreateContractV2Spec {
        source_account: account_strkey(1),
        preimage: ContractIdPreimageInput::Address {
            address: account_strkey(2),
            salt: "0xdeadbeef".to_string(),
        },
        executable: ContractExecutableInput::StellarAsset,
        constructor_args: Vec::new(),
        sequence_number: 1,
    })
    .unwrap_err();
    assert!(matches!(
        bad_salt,
        BuilderError::ArgumentConversionError { kind: "salt", .. }
    ));

    let bad_hash = build_create_contract_v2_transaction_envelope(&CreateContractV2Spec {
        source_account: account_strkey(1),
        preimage: ContractIdPreimageInput::Address {
            address: account_strkey(2),
            salt: "00".repeat(32),
        },
        executable: ContractExecutableInput::WasmHash("zzzz".to_string()),
        constructor_args: Vec::new(),
        sequence_number: 1,
    })
    .unwrap_err();
    assert!(matches!(
        bad_hash,
        BuilderError::ArgumentConversionError {
            kind: "wasm_hash",
            ..
        }
    ));

    let bad_address = build_create_contract_v2_transaction_envelope(&CreateContractV2Spec {
        source_account: account_strkey(1),
        preimage: ContractIdPreimageInput::Address {
            address: "not-an-address".to_string(),
            salt: "00".repeat(32),
        },
        executable: ContractExecutableInput::StellarAsset,
        constructor_args: Vec::new(),
        sequence_number: 1,
    })
    .unwrap_err();
    assert!(matches!(
        bad_address,
        BuilderError::ArgumentConversionError {
            kind: "address",
            ..
        }
    ));
}

#[test]
fn builds_create_contract_v2_with_muxed_deployer_and_uppercase_hex_prefixes() {
    let muxed = StrkeyMuxedAccount {
        ed25519: [6; 32],
        id: 99,
    }
    .to_string()
    .to_string();
    let spec = CreateContractV2Spec {
        source_account: account_strkey(1),
        preimage: ContractIdPreimageInput::Address {
            address: muxed,
            salt: format!("0X{}", "12".repeat(32)),
        },
        executable: ContractExecutableInput::WasmHash(format!("0X{}", "34".repeat(32))),
        constructor_args: vec![ScValInput::Symbol("init".to_string())],
        sequence_number: 0,
    };

    let base64 = build_create_contract_v2_transaction_envelope(&spec).expect("builds");
    let envelope = TransactionEnvelope::from_xdr_base64(&base64, Limits::none())
        .expect("the built envelope must decode as valid XDR");
    let TransactionEnvelope::Tx(envelope) = envelope else {
        panic!("expected a transaction envelope");
    };
    assert!(envelope.signatures.is_empty());
    assert_eq!(envelope.tx.fee, 100);
    assert_eq!(envelope.tx.seq_num, SequenceNumber(0));
    let OperationBody::InvokeHostFunction(invoke) = &envelope.tx.operations[0].body else {
        panic!("expected InvokeHostFunction");
    };
    assert!(invoke.auth.is_empty());
    let HostFunction::CreateContractV2(create_args) = &invoke.host_function else {
        panic!("expected CreateContractV2");
    };
    assert_eq!(
        create_args.contract_id_preimage,
        ContractIdPreimage::Address(ContractIdPreimageFromAddress {
            address: ScAddress::MuxedAccount(MuxedEd25519Account {
                id: 99,
                ed25519: Uint256([6; 32]),
            }),
            salt: Uint256([0x12; 32]),
        })
    );
    assert_eq!(
        create_args.executable,
        ContractExecutable::Wasm(Hash([0x34; 32]))
    );
}

#[test]
fn rejects_create_contract_v2_invalid_lengths_source_and_constructor_args() {
    let valid_salt = "00".repeat(32);

    let bad_source = build_create_contract_v2_transaction_envelope(&CreateContractV2Spec {
        source_account: "bad".to_string(),
        preimage: ContractIdPreimageInput::Address {
            address: account_strkey(2),
            salt: valid_salt.clone(),
        },
        executable: ContractExecutableInput::StellarAsset,
        constructor_args: Vec::new(),
        sequence_number: 1,
    })
    .unwrap_err();
    assert!(matches!(
        bad_source,
        BuilderError::InvalidSourceAccount { .. }
    ));

    for bad_hex in ["0xabc".to_string(), "aa".repeat(31), "aa".repeat(33)] {
        let salt_err = build_create_contract_v2_transaction_envelope(&CreateContractV2Spec {
            source_account: account_strkey(1),
            preimage: ContractIdPreimageInput::Address {
                address: account_strkey(2),
                salt: bad_hex.clone(),
            },
            executable: ContractExecutableInput::StellarAsset,
            constructor_args: Vec::new(),
            sequence_number: 1,
        })
        .unwrap_err();
        assert!(matches!(
            salt_err,
            BuilderError::ArgumentConversionError { kind: "salt", .. }
        ));

        let hash_err = build_create_contract_v2_transaction_envelope(&CreateContractV2Spec {
            source_account: account_strkey(1),
            preimage: ContractIdPreimageInput::Address {
                address: account_strkey(2),
                salt: valid_salt.clone(),
            },
            executable: ContractExecutableInput::WasmHash(bad_hex),
            constructor_args: Vec::new(),
            sequence_number: 1,
        })
        .unwrap_err();
        assert!(matches!(
            hash_err,
            BuilderError::ArgumentConversionError {
                kind: "wasm_hash",
                ..
            }
        ));
    }

    let bad_ctor = build_create_contract_v2_transaction_envelope(&CreateContractV2Spec {
        source_account: account_strkey(1),
        preimage: ContractIdPreimageInput::Address {
            address: account_strkey(2),
            salt: valid_salt,
        },
        executable: ContractExecutableInput::StellarAsset,
        constructor_args: vec![ScValInput::Symbol("x".repeat(33))],
        sequence_number: 1,
    })
    .unwrap_err();
    assert!(matches!(bad_ctor, BuilderError::InvalidArgument(_)));
}
