// SPDX-License-Identifier: MIT
// Port of Rootbit compare/full.root at ec5fd4d5fce63b28d5b73841d6b2885266edd277.
// Copyright (c) 2026 Rootbit contributors. See examples/finance/LICENSE.rootbit.
pragma solidity >=0.8.24 <0.10.0;

/// Public arithmetic workload with the same raw word layout as Raspel state evm.
contract Finance {
    uint256 private constant MAX = type(uint64).max;
    uint256 private constant SCALE = 1e18;

    struct Inputs {
        uint256 op;
        uint256 a;
        uint256 b;
        uint256 c;
        uint256 d;
        uint256 e;
        uint256 f;
        uint256 g;
        uint256 h;
        uint256 i;
    }

    struct Result {
        uint256 status;
        uint256 p;
        uint256 q;
        uint256 r;
        uint256 s;
        uint256 t;
    }

    Result private last; // slots 0..5, one word per field
    uint256 private controller; // slot 6, full-word comparison

    constructor() {
        controller = uint160(msg.sender);
    }

    fallback() external {
        require(uint160(msg.sender) == controller && msg.data.length == 320);
        Inputs calldata x;
        // Ten static words starting at byte zero, with no function selector.
        assembly ("memory-safe") { x := 0 }
        require((x.op | x.a | x.b | x.c | x.d | x.e | x.f | x.g | x.h | x.i) <= MAX);
        require((last.status | last.p | last.q | last.r | last.s | last.t) <= MAX);

        // Use exact 256-bit intermediates. Check narrowing at each point where
        // a later operation could hide overflow, then check all final fields.
        Result memory y;
        y.status = 1;
        if (x.op <= 7) {
            if (x.op <= 2) allocation(x, y);
            else if (x.op <= 4) swap(x, y);
            else if (x.op <= 6) liquidity(x, y);
            else buy(x, y);
        } else if (x.op <= 10) {
            if (x.op == 8) rates(x, y);
            else balances(x, y);
        } else if (x.op <= 12) {
            if (x.op == 11) rent(x, y);
            else computeBudget(x, y);
        } else if (x.op == 13) {
            reward(x, y);
        } else {
            require(x.op == 14);
            capacity(x, y);
        }
        require((y.p | y.q | y.r | y.s | y.t) <= MAX);
        last = y;
        assembly ("memory-safe") { return(y, 192) }
    }

    function min(uint256 a, uint256 b) private pure returns (uint256) {
        return a < b ? a : b;
    }

    function allocation(Inputs calldata x, Result memory y) private pure {
        unchecked {
            if (x.op == 1) {
                require(x.a >= 10_000_000 && x.c >= 1 && x.c <= 10_000);
                y.p = (x.a > x.b ? x.a : x.b) * x.c / 10_000;
                y.q = x.d < y.p ? y.p - x.d : 0;
                y.r = x.e <= y.q ? 1 : 0;
            } else {
                require(x.op == 2 && x.b != 0 && x.a <= x.b && x.c <= x.b);
                y.p = x.a * x.d / x.b;
                y.q = x.a * (x.b - x.c) / x.b;
            }
        }
    }

    function protocol(uint256 rate) private pure returns (uint256) {
        unchecked {
            uint256 share = min(rate / 2, 2_500_000);
            return rate > 10_000_000 ? share + (rate - 10_000_000) / 10 : share;
        }
    }

    function swap(Inputs calldata x, Result memory y) private pure {
        unchecked {
            require(x.f >= 500_000 && x.f <= 890_000_000 && x.g <= 10_000);
            uint256 left = x.a + x.c;
            uint256 right = x.b + x.d;
            require(left != 0 && right != 0 && (left | right) <= MAX);
            uint256 amount = x.e;
            if (x.op == 4) {
                require(left + x.e <= MAX);
                amount = right * x.e / (left + x.e);
                require(amount < x.b);
            }
            uint256 fee = (amount * x.f + 999_999_999) / 1e9;
            require(fee < amount);
            uint256 net = amount - fee;
            // protocol(f) <= f, hence rounding both up preserves share <= fee.
            y.t = (amount * protocol(x.f) + 999_999_999) / 1e9;
            uint256 reinvest = (fee - y.t) * x.g / 10_000;
            y.s = fee - y.t - reinvest;
            if (x.op == 3) {
                require(left + net <= MAX);
                y.p = right * net / (left + net);
                require(y.p != 0 && y.p < x.b);
                y.q = x.a + net + reinvest;
                y.r = x.b - y.p;
            } else {
                y.p = net;
                y.q = x.a + x.e;
                y.r = x.b - amount + reinvest;
            }
        }
    }

    function liquidity(Inputs calldata x, Result memory y) private pure {
        unchecked {
            if (x.op == 5) {
                require(x.e != 0 && (x.c | x.d) != 0);
                uint256 a = x.c == 0 ? MAX : x.a * x.e / x.c;
                uint256 b = x.d == 0 ? MAX : x.b * x.e / x.d;
                // Check both before taking the minimum.
                require((a | b) <= MAX);
                y.p = min(a, b);
                require(y.p != 0 && y.p >= x.f);
                y.q = (y.p * x.c + x.e - 1) / x.e;
                y.r = (y.p * x.d + x.e - 1) / x.e;
                require(y.q <= x.a && y.r <= x.b);
            } else {
                require(x.a != 0 && x.a <= x.d);
                y.p = x.a * x.b / x.d;
                y.q = x.a * x.c / x.d;
                require(y.p >= x.e && y.q >= x.f);
            }
        }
    }

    function withFees(uint256 base) private pure returns (uint256) {
        unchecked {
            return base + (base * 195 + 9_999) / 10_000 + (base * 30 + 9_999) / 10_000;
        }
    }

    function buy(Inputs calldata x, Result memory y) private pure {
        unchecked {
            require(x.a >= 10_000_000 && x.b >= 10_000_000 && x.b <= 91_492_610_144);
            uint256 budget = min(x.a, x.b);
            uint256 cash = budget - budget / 20;
            uint256 base = cash * 10_000 / 10_225;
            if (withFees(base) > cash) {
                --base;
                if (withFees(base) > cash) --base;
            }
            // The lower bound on budget keeps the strict numerator positive.
            uint256 supply = 1_073_000_000_000_000;
            y.p = min((base * supply - 1) / (30_000_000_000 + base), 793_100_000_000_000);
            uint256 actual = 30_000_000_000 * y.p / (supply - y.p) + 1;
            y.s = withFees(actual);
            require(y.s <= cash && cash - y.s <= 2);
            y.q = min(budget, y.s + y.s / 19);
            y.r = y.q / 20;
            require(y.q - y.r == y.s);
            y.t = x.a - y.q;
        }
    }

    // The caller bounds the factor by SCALE and the exponent by 65535.
    function power(uint256 factor, uint256 n) private pure returns (uint256 value) {
        unchecked {
            value = SCALE;
            while (n != 0) {
                if ((n & 1) != 0) value = value * factor / SCALE;
                n >>= 1;
                if (n != 0) factor = factor * factor / SCALE;
            }
        }
    }

    function rates(Inputs calldata x, Result memory y) private pure {
        unchecked {
            require(x.a <= 2 && x.b >= 500_000 && x.b <= 890_000_000);
            require(x.c <= type(uint16).max && (x.h | x.i) <= type(uint24).max);
            if (x.a == 1) require(x.c * x.e <= x.b);
            if (x.a == 2) require(x.e <= 10_000);
            y.p = x.b;
            if (x.a != 0 && x.d != 0) {
                uint256 k = x.g >= x.f ? min(x.c, (x.g - x.f) / x.d) : x.c;
                if (x.a == 1) y.p -= k * x.e;
                else y.p = x.b * power((10_000 - x.e) * 1e14, k) / SCALE;
            }
            y.q = (x.h * x.h * x.i + 99_999_999_999) / 1e11;
            y.r = min(y.p + y.q, 890_000_000);
            y.s = protocol(y.r);
        }
    }

    function balances(Inputs calldata x, Result memory y) private pure {
        unchecked {
            if (x.op == 9) {
                if (x.f < x.a) return;
                uint256 periods = x.b == 0 ? x.e : min(x.e, (x.f - x.a) / x.b);
                y.p = x.c + periods * x.d;
            } else {
                uint256 debitA = x.b + x.c + x.d;
                uint256 debitB = x.f + x.g + x.h;
                require(x.a >= debitA && x.e >= debitB);
                y.p = x.a - debitA;
                y.q = x.e - debitB;
            }
        }
    }

    function rent(Inputs calldata x, Result memory y) private pure {
        unchecked {
            require(x.b <= 10_485_760 && x.d <= 10_485_760);
            require(x.e <= type(uint32).max && x.f >= 1 && x.f <= 2);
            uint256 rate = x.e * x.f;
            y.p = (128 + x.b) * rate;
            y.q = (128 + x.d) * rate;
            if (x.c == 0 || x.c >= y.q || (x.b == x.d && x.c <= x.a && x.a < y.p)) y.r = 1;
        }
    }

    function computeBudget(Inputs calldata x, Result memory y) private pure {
        unchecked {
            require(x.a <= 1 && (x.b | x.c) <= type(uint32).max);
            require(x.d >= 32_768 && x.d <= 262_144 && x.d % 1024 == 0);
            require(x.f != 0 && x.f <= type(uint16).max);
            y.p = min(x.b, 1_400_000);
            y.q = min(x.c, 67_108_864);
            y.r = x.e;
            if (x.a == 0) {
                require(x.c != 0);
                if (x.e > 13_176_245_766_935) y.r = MAX;
                else {
                    uint256 priceUnits = x.e * y.p;
                    y.r = priceUnits > MAX - 999_999 ? 0 : (priceUnits + 999_999) / 1e6;
                }
            }
            y.s = min(MAX, y.r + 5_000 * x.f);
        }
    }

    function reward(Inputs calldata x, Result memory y) private pure {
        unchecked {
            require(x.a != 0 && x.a <= 12 && x.b <= 16_320 && x.c <= 16_320 && x.d <= 16_320);
            require(x.e <= 64 && x.g <= 1_400_000 && x.h <= 67_108_864);
            uint256 pages = x.h == 0 ? 1 : (x.h + 32_767) / 32_768;
            y.p = x.a * 720 + x.b * 2_400 + x.c * 6_690 + x.d * 4_800
                + x.e * 300 + min(x.f, 65_535) / 4 + x.g + pages * 8;
            // This operation explicitly wraps the reward at 64 bits before capping it.
            uint256 paid = min(uint64(x.i + 2_500 * (x.a + x.b + x.c + x.d)), type(uint40).max);
            y.q = paid * 1e6 / (y.p + 1);
        }
    }

    function capacity(Inputs calldata x, Result memory y) private pure {
        unchecked {
            require(x.a <= 50_000_000 && x.b <= 50_000_000 && x.c <= 20_000_000);
            require((x.d | x.e) <= type(uint32).max);
            y.q = x.a + x.d;
            y.r = x.b + x.e;
            y.s = x.c + x.d;
            if (y.q <= 50_000_000 && y.r <= 50_000_000 && y.s <= 20_000_000) y.p = 1;
        }
    }
}
