# Run a Raspel predicate in EthereumJS

From the repository root, use Rust 1.89+, Z3, Node.js 24 and npm.

```sh
cargo build --release --locked --manifest-path compiler/Cargo.toml
./benchmarks/evm/run.sh
```

The [runner](run.sh) installs `@ethereumjs/evm@10.1.2` with lifecycle scripts disabled in a temporary directory. Package installation needs network access. The [test](check.mjs) compiles a public predicate, executes its runtime bytecode locally with `runCode` and compares each 32-byte result with a JavaScript BigInt calculation. It uses no node endpoint, account or deployment.

The 128 decisions cover both branches, signed 64-bit extremes, ties and false assumptions. Eight calls must revert with empty data. They include a noncanonical Boolean in an unused field and a call carrying value.

The emitted bytes are **runtime code**. Send exactly one 32-byte big-endian word per policy input in declaration order, with no function selector. Integers must be sign-extended from 64 bits and Booleans must be zero or one. The result is one only when every assumption and the predicate hold. All calldata is public. The emitter enforces the [EIP-170 runtime size limit](https://eips.ethereum.org/EIPS/eip-170).
