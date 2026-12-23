//! Roundtrip, JSON, typed-helper, fixture-runner, and malformed-input
//! coverage for the XDR types added for Soroban configuration and
//! state-archival fixtures (#930), the classic ledger entry payloads
//! (#931), and the `Asset`/`MuxedAccount`/`SignerKey` primitives (#932).
//!
//! Every value goes through the generic `decode`/`encode`/`to_json` path a
//! fixture takes, and (where a typed helper exists) the typed
//! `decode_*`/`encode_*` pair must agree byte for byte.

use std::path::Path;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;

use canary_core::{
    CacheStore, ExecutionContext, FixtureStore, GitContext, NetworkContext, NetworkName,
    ProjectContext, ProjectType, ProtocolVersion, RunOptions, Status,
};
use canary_fixtures::parse_fixture_str;
use canary_xdr::{
    decode, decode_account_entry, decode_asset, decode_claimable_balance_entry,
    decode_config_setting_entry, decode_data_entry, decode_ledger_key, decode_liquidity_pool_entry,
    decode_muxed_account, decode_offer_entry, decode_signer_key, decode_trust_line_entry,
    decode_ttl_entry, encode, encode_account_entry, encode_asset, encode_claimable_balance_entry,
    encode_config_setting_entry, encode_data_entry, encode_ledger_key, encode_liquidity_pool_entry,
    encode_muxed_account, encode_offer_entry, encode_signer_key, encode_trust_line_entry,
    encode_ttl_entry, DecodedValue, DefaultXdrRunner, XdrFixture, XdrRunner, XdrTypeName,
};
use stellar_xdr::{
    AccountEntry, AccountId, AlphaNum4, Asset, AssetCode4, BumpSequenceResult,
    ClaimableBalanceEntry, ConfigSettingEntry, ContractEvent, ContractEventBody, ContractEventType,
    ContractEventV0, DataEntry, DiagnosticEvent, ExtensionPoint, Hash, LedgerKey,
    LiquidityPoolEntry, MuxedAccount, MuxedAccountMed25519, OfferEntry, OperationMetaV2,
    OperationResult, OperationResultTr, PublicKey, ScVal, SignerKey, SorobanTransactionMeta,
    SorobanTransactionMetaExt, SorobanTransactionMetaV2, TransactionEvent, TransactionEventStage,
    TransactionMeta, TransactionMetaV3, TransactionMetaV4, TransactionResult, TransactionResultExt,
    TransactionResultResult, TrustLineEntry, TtlEntry, Uint256, WriteXdr,
};

fn assert_generic_roundtrip(type_name: XdrTypeName, value: &DecodedValue) {
    let encoded = encode(value).expect("encodes");
    let decoded = decode(type_name, &encoded).expect("decodes");
    assert_eq!(decoded.type_name(), type_name);
    assert_eq!(
        encode(&decoded).expect("re-encodes"),
        encoded,
        "{type_name} must round-trip byte for byte"
    );
    assert_eq!(
        decoded.to_json().expect("to_json"),
        value.to_json().expect("to_json"),
        "{type_name} JSON must survive a roundtrip"
    );
}

fn issuer(seed: u8) -> AccountId {
    AccountId(PublicKey::PublicKeyTypeEd25519(Uint256([seed; 32])))
}

#[test]
fn config_setting_and_ttl_entries_roundtrip_and_match_typed_helpers() {
    let config = ConfigSettingEntry::ContractDataKeySizeBytes(1_234);
    let value = DecodedValue::ConfigSettingEntry(config.clone());
    assert_generic_roundtrip(XdrTypeName::ConfigSettingEntry, &value);
    assert_eq!(
        value.to_json().unwrap(),
        serde_json::json!({ "contract_data_key_size_bytes": 1234 })
    );
    let typed_base64 = encode_config_setting_entry(&config).expect("typed encodes");
    assert_eq!(encode(&value).unwrap(), typed_base64);
    assert_eq!(decode_config_setting_entry(&typed_base64).unwrap(), config);

    // A second union arm, so the test does not only exercise `u32` payloads.
    let max_size = ConfigSettingEntry::ContractMaxSizeBytes(65_536);
    assert_generic_roundtrip(
        XdrTypeName::ConfigSettingEntry,
        &DecodedValue::ConfigSettingEntry(max_size),
    );

    let ttl = TtlEntry {
        key_hash: Hash([7; 32]),
        live_until_ledger_seq: 9_876_543,
    };
    let value = DecodedValue::TtlEntry(ttl.clone());
    assert_generic_roundtrip(XdrTypeName::TtlEntry, &value);
    let json = value.to_json().unwrap();
    assert_eq!(json["live_until_ledger_seq"], serde_json::json!(9_876_543));
    assert_eq!(
        json["key_hash"],
        serde_json::json!("0707070707070707070707070707070707070707070707070707070707070707")
    );
    let typed_base64 = encode_ttl_entry(&ttl).expect("typed encodes");
    assert_eq!(encode(&value).unwrap(), typed_base64);
    assert_eq!(decode_ttl_entry(&typed_base64).unwrap(), ttl);
}

#[test]
fn classic_ledger_entry_payloads_roundtrip_and_match_typed_helpers() {
    let account = AccountEntry {
        account_id: issuer(1),
        balance: 10_000,
        num_sub_entries: 3,
        flags: 1,
        ..AccountEntry::default()
    };
    let value = DecodedValue::AccountEntry(account.clone());
    assert_generic_roundtrip(XdrTypeName::AccountEntry, &value);
    assert_eq!(
        value.to_json().unwrap()["balance"],
        serde_json::json!("10000")
    );
    let typed_base64 = encode_account_entry(&account).expect("typed encodes");
    assert_eq!(encode(&value).unwrap(), typed_base64);
    assert_eq!(decode_account_entry(&typed_base64).unwrap(), account);

    let trustline = TrustLineEntry {
        account_id: issuer(2),
        balance: 500,
        limit: 9_999,
        flags: 2,
        ..TrustLineEntry::default()
    };
    let value = DecodedValue::TrustLineEntry(trustline.clone());
    assert_generic_roundtrip(XdrTypeName::TrustLineEntry, &value);
    assert_eq!(
        value.to_json().unwrap()["balance"],
        serde_json::json!("500")
    );
    assert_eq!(value.to_json().unwrap()["limit"], serde_json::json!("9999"));
    let typed_base64 = encode_trust_line_entry(&trustline).expect("typed encodes");
    assert_eq!(encode(&value).unwrap(), typed_base64);
    assert_eq!(decode_trust_line_entry(&typed_base64).unwrap(), trustline);

    let offer = OfferEntry {
        seller_id: issuer(3),
        offer_id: 42,
        amount: 777,
        ..OfferEntry::default()
    };
    let value = DecodedValue::OfferEntry(offer.clone());
    assert_generic_roundtrip(XdrTypeName::OfferEntry, &value);
    assert_eq!(
        value.to_json().unwrap()["offer_id"],
        serde_json::json!("42")
    );
    assert_eq!(value.to_json().unwrap()["amount"], serde_json::json!("777"));
    let typed_base64 = encode_offer_entry(&offer).expect("typed encodes");
    assert_eq!(encode(&value).unwrap(), typed_base64);
    assert_eq!(decode_offer_entry(&typed_base64).unwrap(), offer);

    let data = DataEntry {
        account_id: issuer(4),
        ..DataEntry::default()
    };
    let value = DecodedValue::DataEntry(data.clone());
    assert_generic_roundtrip(XdrTypeName::DataEntry, &value);
    let typed_base64 = encode_data_entry(&data).expect("typed encodes");
    assert_eq!(encode(&value).unwrap(), typed_base64);
    assert_eq!(decode_data_entry(&typed_base64).unwrap(), data);

    let claimable = ClaimableBalanceEntry {
        asset: Asset::Native,
        amount: 12_345,
        ..ClaimableBalanceEntry::default()
    };
    let value = DecodedValue::ClaimableBalanceEntry(claimable.clone());
    assert_generic_roundtrip(XdrTypeName::ClaimableBalanceEntry, &value);
    assert_eq!(
        value.to_json().unwrap()["amount"],
        serde_json::json!("12345")
    );
    let typed_base64 = encode_claimable_balance_entry(&claimable).expect("typed encodes");
    assert_eq!(encode(&value).unwrap(), typed_base64);
    assert_eq!(
        decode_claimable_balance_entry(&typed_base64).unwrap(),
        claimable
    );

    let pool = LiquidityPoolEntry::default();
    let value = DecodedValue::LiquidityPoolEntry(pool.clone());
    assert_generic_roundtrip(XdrTypeName::LiquidityPoolEntry, &value);
    let typed_base64 = encode_liquidity_pool_entry(&pool).expect("typed encodes");
    assert_eq!(encode(&value).unwrap(), typed_base64);
    assert_eq!(decode_liquidity_pool_entry(&typed_base64).unwrap(), pool);
}

#[test]
fn asset_muxed_account_and_signer_key_roundtrip_and_match_typed_helpers() {
    let native = Asset::Native;
    let value = DecodedValue::Asset(native.clone());
    assert_generic_roundtrip(XdrTypeName::Asset, &value);
    assert_eq!(value.to_json().unwrap(), serde_json::json!("native"));
    let typed_base64 = encode_asset(&native).expect("typed encodes");
    assert_eq!(encode(&value).unwrap(), typed_base64);
    assert_eq!(decode_asset(&typed_base64).unwrap(), native);

    let credit = Asset::CreditAlphanum4(AlphaNum4 {
        asset_code: AssetCode4(*b"USDC"),
        issuer: issuer(9),
    });
    let value = DecodedValue::Asset(credit.clone());
    assert_generic_roundtrip(XdrTypeName::Asset, &value);
    assert_eq!(
        value.to_json().unwrap(),
        serde_json::to_value(&credit).unwrap()
    );
    let typed_base64 = encode_asset(&credit).expect("typed encodes");
    assert_eq!(decode_asset(&typed_base64).unwrap(), credit);

    let muxed = MuxedAccount::MuxedEd25519(MuxedAccountMed25519 {
        id: 42,
        ed25519: Uint256([9; 32]),
    });
    let value = DecodedValue::MuxedAccount(muxed.clone());
    assert_generic_roundtrip(XdrTypeName::MuxedAccount, &value);
    assert!(
        value
            .to_json()
            .unwrap()
            .as_str()
            .is_some_and(|s| s.starts_with('M')),
        "muxed accounts serialize as M... strkeys: {}",
        value.to_json().unwrap()
    );
    let typed_base64 = encode_muxed_account(&muxed).expect("typed encodes");
    assert_eq!(encode(&value).unwrap(), typed_base64);
    assert_eq!(decode_muxed_account(&typed_base64).unwrap(), muxed);

    let plain = MuxedAccount::Ed25519(Uint256([3; 32]));
    assert_generic_roundtrip(
        XdrTypeName::MuxedAccount,
        &DecodedValue::MuxedAccount(plain),
    );

    let signer = SignerKey::HashX(Uint256([5; 32]));
    let value = DecodedValue::SignerKey(signer.clone());
    assert_generic_roundtrip(XdrTypeName::SignerKey, &value);
    assert_eq!(
        value.to_json().unwrap(),
        serde_json::to_value(&signer).unwrap()
    );
    let typed_base64 = encode_signer_key(&signer).expect("typed encodes");
    assert_eq!(encode(&value).unwrap(), typed_base64);
    assert_eq!(decode_signer_key(&typed_base64).unwrap(), signer);

    let pre_auth = SignerKey::PreAuthTx(Uint256([6; 32]));
    assert_generic_roundtrip(XdrTypeName::SignerKey, &DecodedValue::SignerKey(pre_auth));
}

#[test]
fn ledger_key_roundtrips_and_matches_typed_helpers() {
    let key = LedgerKey::Account(stellar_xdr::LedgerKeyAccount {
        account_id: issuer(5),
    });
    let value = DecodedValue::LedgerKey(Box::new(key.clone()));
    assert_generic_roundtrip(XdrTypeName::LedgerKey, &value);
    assert_eq!(value.type_name(), XdrTypeName::LedgerKey);
    assert_eq!(
        value.to_json().unwrap(),
        serde_json::to_value(&key).unwrap(),
        "LedgerKey JSON must match stellar-xdr's representation"
    );
    let typed_base64 = encode_ledger_key(&key).expect("typed encodes");
    assert_eq!(encode(&value).unwrap(), typed_base64);
    assert_eq!(decode_ledger_key(&typed_base64).unwrap(), key);

    // Truncated and trailing-byte inputs are rejected by the typed helper.
    let bytes = STANDARD.decode(&typed_base64).unwrap();
    let truncated = STANDARD.encode(&bytes[..bytes.len() / 2]);
    assert!(decode_ledger_key(&truncated).is_err());
    let mut trailing = bytes;
    trailing.extend_from_slice(&[0, 0, 0, 0]);
    assert!(decode_ledger_key(&STANDARD.encode(&trailing)).is_err());
}

#[test]
fn malformed_xdr_is_rejected_for_every_new_type() {
    let defaults: [(XdrTypeName, DecodedValue); 12] = [
        (
            XdrTypeName::ConfigSettingEntry,
            DecodedValue::ConfigSettingEntry(ConfigSettingEntry::default()),
        ),
        (
            XdrTypeName::TtlEntry,
            DecodedValue::TtlEntry(TtlEntry::default()),
        ),
        (
            XdrTypeName::AccountEntry,
            DecodedValue::AccountEntry(AccountEntry::default()),
        ),
        (
            XdrTypeName::TrustLineEntry,
            DecodedValue::TrustLineEntry(TrustLineEntry::default()),
        ),
        (
            XdrTypeName::OfferEntry,
            DecodedValue::OfferEntry(OfferEntry::default()),
        ),
        (
            XdrTypeName::DataEntry,
            DecodedValue::DataEntry(DataEntry::default()),
        ),
        (
            XdrTypeName::ClaimableBalanceEntry,
            DecodedValue::ClaimableBalanceEntry(ClaimableBalanceEntry::default()),
        ),
        (
            XdrTypeName::LiquidityPoolEntry,
            DecodedValue::LiquidityPoolEntry(LiquidityPoolEntry::default()),
        ),
        (XdrTypeName::Asset, DecodedValue::Asset(Asset::default())),
        (
            XdrTypeName::MuxedAccount,
            DecodedValue::MuxedAccount(MuxedAccount::default()),
        ),
        (
            XdrTypeName::SignerKey,
            DecodedValue::SignerKey(SignerKey::default()),
        ),
        (
            XdrTypeName::LedgerKey,
            DecodedValue::LedgerKey(Box::default()),
        ),
    ];

    let corrupt_discriminant = STANDARD.encode([0xff_u8; 32]);
    for (type_name, default) in &defaults {
        for input in [
            "not-valid-base64-xdr!!!".to_string(),
            String::new(),
            "AAAA".to_string(),
            corrupt_discriminant.clone(),
        ] {
            assert!(
                decode(*type_name, &input).is_err(),
                "{type_name} must reject {input:?}"
            );
        }

        let encoded = encode(default).expect("default encodes");
        let bytes = STANDARD.decode(&encoded).expect("base64");
        let truncated = STANDARD.encode(&bytes[..bytes.len() / 2]);
        assert!(
            decode(*type_name, &truncated).is_err(),
            "{type_name} must reject a truncated payload"
        );

        let mut trailing = bytes;
        trailing.extend_from_slice(&[0, 0, 0, 0]);
        assert!(
            decode(*type_name, &STANDARD.encode(&trailing)).is_err(),
            "{type_name} must reject trailing bytes"
        );
    }
}

fn test_context() -> ExecutionContext {
    ExecutionContext {
        protocol: ProtocolVersion(28),
        project: ProjectContext {
            root: ".".into(),
            name: "test".into(),
            project_type: ProjectType::Unknown,
            capabilities: vec![],
        },
        network: NetworkContext {
            name: NetworkName::Testnet,
            rpc_url: "https://example.invalid".into(),
            passphrase: "Test SDF Network ; September 2015".into(),
            observed_protocol: None,
        },
        fixtures: FixtureStore::default(),
        git: GitContext::default(),
        cache: CacheStore::new(std::env::temp_dir().join("canary-xdr-new-types-cache")),
        options: RunOptions::default(),
    }
}

/// The fixture runner must accept the new type names for the `roundtrip`
/// and `decode-json-equals` assertions (#930's acceptance criteria), which
/// is the path fixture files actually take.
#[test]
fn fixture_runner_roundtrip_and_decode_json_equals_for_the_new_types() {
    let cases: Vec<(XdrTypeName, DecodedValue)> = vec![
        (
            XdrTypeName::ConfigSettingEntry,
            DecodedValue::ConfigSettingEntry(ConfigSettingEntry::ContractDataKeySizeBytes(1234)),
        ),
        (
            XdrTypeName::TtlEntry,
            DecodedValue::TtlEntry(TtlEntry {
                key_hash: Hash([7; 32]),
                live_until_ledger_seq: 9_876_543,
            }),
        ),
        (
            XdrTypeName::AccountEntry,
            DecodedValue::AccountEntry(AccountEntry {
                balance: 10_000,
                ..AccountEntry::default()
            }),
        ),
        (
            XdrTypeName::LiquidityPoolEntry,
            DecodedValue::LiquidityPoolEntry(LiquidityPoolEntry::default()),
        ),
        (XdrTypeName::Asset, DecodedValue::Asset(Asset::Native)),
        (
            XdrTypeName::SignerKey,
            DecodedValue::SignerKey(SignerKey::HashX(Uint256([5; 32]))),
        ),
    ];

    for (index, (type_name, value)) in cases.iter().enumerate() {
        let base64 = encode(value).expect("encodes");
        assert!(!value.to_json().unwrap().to_string().is_empty());

        let roundtrip_body = format!(
            "id = \"p28-xdr-new-{index}\"\nprotocol = 28\nsurface = \"xdr\"\ncategory = \"xdr-types\"\ndescription = \"new type roundtrip\"\ntype = \"{type_name}\"\nkind = \"roundtrip\"\nvalue_base64 = \"{base64}\"\n"
        );
        let fixture = XdrFixture::from_loaded(
            &parse_fixture_str(&roundtrip_body, Path::new("test.toml")).unwrap(),
        )
        .unwrap();
        let result = DefaultXdrRunner.run(&fixture, &test_context()).unwrap();
        assert_eq!(
            result.status,
            Status::Pass,
            "{type_name} roundtrip: {result:?}"
        );

        let json_text = serde_json::to_string_pretty(&value.to_json().unwrap()).unwrap();
        let json_body = format!(
            "id = \"p28-xdr-new-json-{index}\"\nprotocol = 28\nsurface = \"xdr\"\ncategory = \"xdr-types\"\ndescription = \"new type json\"\ntype = \"{type_name}\"\nkind = \"decode-json-equals\"\nvalue_base64 = \"{base64}\"\nexpected_json = '''\n{json_text}\n'''\n"
        );
        let fixture = XdrFixture::from_loaded(
            &parse_fixture_str(&json_body, Path::new("test.toml")).unwrap(),
        )
        .unwrap();
        let result = DefaultXdrRunner.run(&fixture, &test_context()).unwrap();
        assert_eq!(
            result.status,
            Status::Pass,
            "{type_name} decode-json-equals: {result:?}"
        );
    }
}

#[test]
fn transaction_result_meta_soroban_meta_and_diagnostic_event_roundtrip_and_reject_invalid() {
    assert_eq!(
        "TransactionResult".parse::<XdrTypeName>().unwrap(),
        XdrTypeName::TransactionResult
    );
    assert_eq!(
        "TransactionMeta".parse::<XdrTypeName>().unwrap(),
        XdrTypeName::TransactionMeta
    );
    assert_eq!(
        "SorobanTransactionMeta".parse::<XdrTypeName>().unwrap(),
        XdrTypeName::SorobanTransactionMeta
    );
    assert_eq!(
        "DiagnosticEvent".parse::<XdrTypeName>().unwrap(),
        XdrTypeName::DiagnosticEvent
    );

    let cases = [
        (
            XdrTypeName::TransactionResult,
            DecodedValue::TransactionResult(Box::default()),
        ),
        (
            XdrTypeName::TransactionMeta,
            DecodedValue::TransactionMeta(Box::new(TransactionMeta::V4(
                TransactionMetaV4::default(),
            ))),
        ),
        (
            XdrTypeName::SorobanTransactionMeta,
            DecodedValue::SorobanTransactionMeta(Box::default()),
        ),
        (
            XdrTypeName::DiagnosticEvent,
            DecodedValue::DiagnosticEvent(DiagnosticEvent::default()),
        ),
    ];

    for (type_name, value) in &cases {
        assert_generic_roundtrip(*type_name, value);

        let raw_bytes = match value {
            DecodedValue::TransactionResult(v) => v.to_xdr(stellar_xdr::Limits::none()).unwrap(),
            DecodedValue::TransactionMeta(v) => v.to_xdr(stellar_xdr::Limits::none()).unwrap(),
            DecodedValue::SorobanTransactionMeta(v) => {
                v.to_xdr(stellar_xdr::Limits::none()).unwrap()
            }
            DecodedValue::DiagnosticEvent(v) => v.to_xdr(stellar_xdr::Limits::none()).unwrap(),
            _ => unreachable!(),
        };

        let truncated = STANDARD.encode(&raw_bytes[..raw_bytes.len() / 2]);
        assert!(
            decode(*type_name, &truncated).is_err(),
            "{type_name} must reject truncated XDR"
        );

        let mut with_trailing = raw_bytes;
        with_trailing.extend_from_slice(&[0x01, 0x02]);
        let trailing_b64 = STANDARD.encode(&with_trailing);
        assert!(
            decode(*type_name, &trailing_b64).is_err(),
            "{type_name} must reject trailing bytes"
        );
    }
}

#[test]
fn populated_transaction_result_and_meta_v3_v4_roundtrip_json_and_reject_invalid() {
    let tx_success = TransactionResult {
        fee_charged: 1_000,
        result: TransactionResultResult::TxSuccess(
            vec![OperationResult::OpInner(OperationResultTr::BumpSequence(
                BumpSequenceResult::Success,
            ))]
            .try_into()
            .unwrap(),
        ),
        ext: TransactionResultExt::V0,
    };

    let tx_failed = TransactionResult {
        fee_charged: 500,
        result: TransactionResultResult::TxFailed(Vec::new().try_into().unwrap()),
        ext: TransactionResultExt::V0,
    };

    let meta_v3 = TransactionMeta::V3(TransactionMetaV3 {
        ext: ExtensionPoint::V0,
        tx_changes_before: Vec::new().try_into().unwrap(),
        operations: Vec::new().try_into().unwrap(),
        tx_changes_after: Vec::new().try_into().unwrap(),
        soroban_meta: Some(SorobanTransactionMeta {
            ext: SorobanTransactionMetaExt::V0,
            events: Vec::new().try_into().unwrap(),
            return_value: ScVal::U32(42),
            diagnostic_events: Vec::new().try_into().unwrap(),
        }),
    });

    let meta_v4 = TransactionMeta::V4(TransactionMetaV4 {
        ext: ExtensionPoint::V0,
        tx_changes_before: Vec::new().try_into().unwrap(),
        operations: vec![OperationMetaV2 {
            ext: ExtensionPoint::V0,
            changes: Vec::new().try_into().unwrap(),
            events: Vec::new().try_into().unwrap(),
        }]
        .try_into()
        .unwrap(),
        tx_changes_after: Vec::new().try_into().unwrap(),
        soroban_meta: Some(SorobanTransactionMetaV2 {
            ext: SorobanTransactionMetaExt::V0,
            return_value: Some(ScVal::Bool(true)),
        }),
        events: vec![TransactionEvent {
            stage: TransactionEventStage::AfterAllTxs,
            event: ContractEvent {
                ext: ExtensionPoint::V0,
                contract_id: None,
                type_: ContractEventType::Contract,
                body: ContractEventBody::V0(ContractEventV0 {
                    topics: vec![ScVal::U32(1)].try_into().unwrap(),
                    data: ScVal::Void,
                }),
            },
        }]
        .try_into()
        .unwrap(),
        diagnostic_events: Vec::new().try_into().unwrap(),
    });

    let cases = [
        (
            XdrTypeName::TransactionResult,
            DecodedValue::TransactionResult(Box::new(tx_success)),
        ),
        (
            XdrTypeName::TransactionResult,
            DecodedValue::TransactionResult(Box::new(tx_failed)),
        ),
        (
            XdrTypeName::TransactionMeta,
            DecodedValue::TransactionMeta(Box::new(meta_v3)),
        ),
        (
            XdrTypeName::TransactionMeta,
            DecodedValue::TransactionMeta(Box::new(meta_v4)),
        ),
    ];

    for (index, (type_name, value)) in cases.iter().enumerate() {
        assert_generic_roundtrip(*type_name, value);
        let base64 = encode(value).expect("encodes");
        let json_text = serde_json::to_string_pretty(&value.to_json().unwrap()).unwrap();

        let roundtrip_body = format!(
            "id = \"p28-xdr-tx-{index}\"\nprotocol = 28\nsurface = \"xdr\"\ncategory = \"xdr-types\"\ndescription = \"tx result/meta roundtrip\"\ntype = \"{type_name}\"\nkind = \"roundtrip\"\nvalue_base64 = \"{base64}\"\n"
        );
        let fixture = XdrFixture::from_loaded(
            &parse_fixture_str(&roundtrip_body, Path::new("tx.toml")).unwrap(),
        )
        .unwrap();
        let result = DefaultXdrRunner.run(&fixture, &test_context()).unwrap();
        assert_eq!(result.status, Status::Pass, "{result:?}");

        let json_body = format!(
            "id = \"p28-xdr-tx-json-{index}\"\nprotocol = 28\nsurface = \"xdr\"\ncategory = \"xdr-types\"\ndescription = \"tx result/meta json\"\ntype = \"{type_name}\"\nkind = \"decode-json-equals\"\nvalue_base64 = \"{base64}\"\nexpected_json = '''\n{json_text}\n'''\n"
        );
        let fixture =
            XdrFixture::from_loaded(&parse_fixture_str(&json_body, Path::new("tx.toml")).unwrap())
                .unwrap();
        let result = DefaultXdrRunner.run(&fixture, &test_context()).unwrap();
        assert_eq!(result.status, Status::Pass, "{result:?}");

        let raw_bytes = match value {
            DecodedValue::TransactionResult(v) => v.to_xdr(stellar_xdr::Limits::none()).unwrap(),
            DecodedValue::TransactionMeta(v) => v.to_xdr(stellar_xdr::Limits::none()).unwrap(),
            _ => unreachable!(),
        };
        let truncated = STANDARD.encode(&raw_bytes[..raw_bytes.len() - 1]);
        assert!(
            decode(*type_name, &truncated).is_err(),
            "{type_name} must reject truncated XDR"
        );

        let mut with_trailing = raw_bytes;
        with_trailing.push(0x00);
        assert!(
            decode(*type_name, &STANDARD.encode(&with_trailing)).is_err(),
            "{type_name} must reject trailing bytes"
        );
    }
}

#[test]
fn populated_soroban_transaction_meta_and_diagnostic_event_roundtrip_json_and_runner() {
    use canary_xdr::{
        decode_diagnostic_event, decode_soroban_transaction_meta, encode_diagnostic_event,
        encode_soroban_transaction_meta,
    };
    use stellar_xdr::{
        ContractEvent, ContractEventBody, ContractEventType, ContractEventV0, ContractId, ScSymbol,
    };

    let contract_event = ContractEvent {
        ext: ExtensionPoint::V0,
        contract_id: Some(ContractId(Hash([0xAB; 32]))),
        type_: ContractEventType::Contract,
        body: ContractEventBody::V0(ContractEventV0 {
            topics: vec![ScVal::Symbol(ScSymbol("transfer".try_into().unwrap()))]
                .try_into()
                .unwrap(),
            data: ScVal::I128(stellar_xdr::Int128Parts { hi: 0, lo: 1_000 }),
        }),
    };

    let diag_success = DiagnosticEvent {
        in_successful_contract_call: true,
        event: contract_event.clone(),
    };
    let diag_failed = DiagnosticEvent {
        in_successful_contract_call: false,
        event: ContractEvent {
            ext: ExtensionPoint::V0,
            contract_id: None,
            type_: ContractEventType::Diagnostic,
            body: ContractEventBody::V0(ContractEventV0 {
                topics: vec![ScVal::Symbol(ScSymbol("fn_call".try_into().unwrap()))]
                    .try_into()
                    .unwrap(),
                data: ScVal::Void,
            }),
        },
    };

    let soroban_meta = SorobanTransactionMeta {
        ext: SorobanTransactionMetaExt::V0,
        events: vec![contract_event].try_into().unwrap(),
        return_value: ScVal::U64(42),
        diagnostic_events: vec![diag_success.clone(), diag_failed.clone()]
            .try_into()
            .unwrap(),
    };

    // Typed helpers must agree byte-for-byte with the generic encode/decode paths.
    let typed_meta_b64 = encode_soroban_transaction_meta(&soroban_meta).expect("encodes meta");
    let generic_meta_b64 = encode(&DecodedValue::SorobanTransactionMeta(Box::new(
        soroban_meta.clone(),
    )))
    .expect("encodes generic meta");
    assert_eq!(typed_meta_b64, generic_meta_b64);
    assert_eq!(
        decode_soroban_transaction_meta(&typed_meta_b64).expect("decodes typed meta"),
        soroban_meta
    );

    let typed_event_b64 = encode_diagnostic_event(&diag_success).expect("encodes event");
    let generic_event_b64 = encode(&DecodedValue::DiagnosticEvent(diag_success.clone()))
        .expect("encodes generic event");
    assert_eq!(typed_event_b64, generic_event_b64);
    assert_eq!(
        decode_diagnostic_event(&typed_event_b64).expect("decodes typed event"),
        diag_success
    );

    // Truncated and trailing-byte inputs must fail for typed helpers too.
    assert!(decode_soroban_transaction_meta(&typed_meta_b64[..typed_meta_b64.len() / 2]).is_err());
    assert!(decode_diagnostic_event(&typed_event_b64[..typed_event_b64.len() / 2]).is_err());

    let cases = [
        (
            XdrTypeName::SorobanTransactionMeta,
            DecodedValue::SorobanTransactionMeta(Box::new(soroban_meta)),
        ),
        (
            XdrTypeName::DiagnosticEvent,
            DecodedValue::DiagnosticEvent(diag_success),
        ),
        (
            XdrTypeName::DiagnosticEvent,
            DecodedValue::DiagnosticEvent(diag_failed),
        ),
    ];

    for (index, (type_name, value)) in cases.iter().enumerate() {
        assert_generic_roundtrip(*type_name, value);
        let base64 = encode(value).expect("encodes");
        let json_text = serde_json::to_string_pretty(&value.to_json().unwrap()).unwrap();

        let roundtrip_body = format!(
            "id = \"p28-xdr-soroban-{index}\"\nprotocol = 28\nsurface = \"xdr\"\ncategory = \"xdr-types\"\ndescription = \"soroban meta/event roundtrip\"\ntype = \"{type_name}\"\nkind = \"roundtrip\"\nvalue_base64 = \"{base64}\"\n"
        );
        let fixture = XdrFixture::from_loaded(
            &parse_fixture_str(&roundtrip_body, Path::new("soroban.toml")).unwrap(),
        )
        .unwrap();
        let result = DefaultXdrRunner.run(&fixture, &test_context()).unwrap();
        assert_eq!(result.status, Status::Pass, "{result:?}");

        let json_body = format!(
            "id = \"p28-xdr-soroban-json-{index}\"\nprotocol = 28\nsurface = \"xdr\"\ncategory = \"xdr-types\"\ndescription = \"soroban meta/event json\"\ntype = \"{type_name}\"\nkind = \"decode-json-equals\"\nvalue_base64 = \"{base64}\"\nexpected_json = '''\n{json_text}\n'''\n"
        );
        let fixture = XdrFixture::from_loaded(
            &parse_fixture_str(&json_body, Path::new("soroban.toml")).unwrap(),
        )
        .unwrap();
        let result = DefaultXdrRunner.run(&fixture, &test_context()).unwrap();
        assert_eq!(result.status, Status::Pass, "{result:?}");
    }
}
