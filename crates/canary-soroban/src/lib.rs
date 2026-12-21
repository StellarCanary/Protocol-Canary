//! Soroban simulation compatibility runner for Stellar Protocol Canary.
//!
//! No secret key is ever required and no transaction is ever submitted:
//! this crate only builds unsigned envelopes and simulates them.

pub mod builder;
pub mod models;
pub mod runner;
pub mod simulation;

pub use builder::{
    build_create_contract_v2_transaction_envelope, build_invoke_transaction_envelope,
    build_upload_wasm_transaction_envelope, BuilderError, ContractExecutableInput,
    ContractIdPreimageInput, CreateContractV2Spec, InvocationSpec, OperationBuilder, ScValInput,
    UploadWasmSpec, ValidationError, MAX_ARG_DEPTH,
};
pub use models::{parse_auth_results, SimulationAuthEntry};
pub use runner::{
    AuthExpectation, DefaultSorobanRunner, SorobanAssertion, SorobanFixture, SorobanFixtureError,
    SorobanRunner,
};
pub use simulation::{simulate, simulate_with_options, SimulationOptions};
