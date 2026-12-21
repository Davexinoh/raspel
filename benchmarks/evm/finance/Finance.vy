#pragma version 0.4.3
# Vyper port of examples/finance/full.ras and Rootbit compare/full.root.
# Copyright (c) 2026 Rootbit contributors. MIT terms in examples/finance/LICENSE.rootbit.
# Ten selector-free U64 words in, six U64 words out. The deployer owns the account.

words: uint256[6]
controller: uint256

SCALE: constant(uint256) = 10**18


@deploy
def __init__():
    self.controller = convert(msg.sender, uint256)


# Products of two U64 values, even with a rounding bias, fit in 128 bits.
# Widen before multiplication and narrow only the final checked quotient.
@internal
@pure
def _muldiv(x: uint64, y: uint64, divisor: uint64) -> uint64:
    product: uint256 = unsafe_mul(convert(x, uint256), convert(y, uint256))
    return convert(product // convert(divisor, uint256), uint64)


@internal
@pure
def _ceil(x: uint64, y: uint64, divisor: uint64) -> uint64:
    product: uint256 = unsafe_mul(convert(x, uint256), convert(y, uint256))
    den: uint256 = convert(divisor, uint256)
    return convert((product + (den - 1)) // den, uint64)


@internal
@pure
def _strict(x: uint64, y: uint64, divisor: uint64) -> uint64:
    product: uint256 = unsafe_mul(convert(x, uint256), convert(y, uint256))
    return convert((product - 1) // convert(divisor, uint256), uint64)


@internal
@pure
def _rate(amount: uint64) -> uint64:
    rate: uint64 = min(amount // 2, 2500000)
    if amount > 10000000:
        rate += (amount - 10000000) // 10
    return rate


@internal
@pure
def _spent(amount: uint64) -> uint64:
    return amount + (amount * 195 + 9999) // 10000 + (amount * 30 + 9999) // 10000


@internal
@pure
def _pow_scaled(x: uint64, count: uint64) -> uint64:
    # The caller bounds both factor and exponent. Every rounded product
    # is at most SCALE, so its numerator is at most SCALE squared.
    factor: uint256 = convert(x, uint256)
    acc: uint256 = SCALE
    n: uint256 = convert(count, uint256)
    for bit: uint256 in range(16):
        if n & 1 != 0:
            acc = unsafe_mul(acc, factor) // SCALE
        n >>= 1
        if n == 0:
            break
        factor = unsafe_mul(factor, factor) // SCALE
    return convert(acc, uint64)


@external
def __default__() -> uint64[6]:
    assert convert(msg.sender, uint256) == self.controller
    assert len(msg.data) == 320
    # Decode all ten words up front, including unused operands.
    inputs: uint64[10] = abi_decode(slice(msg.data, 0, 320), uint64[10])
    assert (self.words[0] | self.words[1] | self.words[2] | self.words[3] | self.words[4] | self.words[5]) <= 18446744073709551615
    op: uint64 = inputs[0]
    a: uint64 = inputs[1]
    b: uint64 = inputs[2]
    c: uint64 = inputs[3]
    d: uint64 = inputs[4]
    e: uint64 = inputs[5]
    f: uint64 = inputs[6]
    g: uint64 = inputs[7]
    h: uint64 = inputs[8]
    i: uint64 = inputs[9]

    p: uint64 = 0
    q: uint64 = 0
    r: uint64 = 0
    s: uint64 = 0
    t: uint64 = 0

    if op == 1:
        assert a >= 10000000 and c >= 1 and c <= 10000
        p = self._muldiv(max(a, b), c, 10000)
        if d < p:
            q = p - d
        r = convert(e <= q, uint64)
    elif op == 2:
        assert b > 0 and a <= b and c <= b
        p = self._muldiv(a, d, b)
        q = self._muldiv(a, b - c, b)
    elif op == 3 or op == 4:
        assert f >= 500000 and f <= 890000000 and g <= 10000
        x: uint64 = a + c
        y: uint64 = b + d
        assert x > 0 and y > 0
        amount: uint64 = e
        if op == 4:
            amount = self._muldiv(y, e, x + e)
            assert amount < b
        fee: uint64 = self._ceil(amount, f, 1000000000)
        t = self._ceil(amount, self._rate(f), 1000000000)
        assert fee < amount
        net: uint64 = amount - fee
        reinvest: uint64 = self._muldiv(fee - t, g, 10000)
        s = fee - t - reinvest
        if op == 3:
            p = self._muldiv(y, net, x + net)
            assert p > 0 and p < b
            q = a + net + reinvest
            r = b - p
        else:
            p = net
            q = a + e
            r = b - amount + reinvest
    elif op == 5:
        assert e > 0 and (c > 0 or d > 0)
        p = max_value(uint64)
        if c > 0:
            p = self._muldiv(a, e, c)
        if d > 0:
            p = min(p, self._muldiv(b, e, d))
        assert p > 0 and p >= f
        q = self._ceil(p, c, e)
        r = self._ceil(p, d, e)
        assert q <= a and r <= b
    elif op == 6:
        assert a > 0 and a <= d
        p = self._muldiv(a, b, d)
        q = self._muldiv(a, c, d)
        assert p >= e and q >= f
    elif op == 7:
        assert a >= 10000000 and b >= 10000000 and b <= 91492610144
        budget: uint64 = min(a, b)
        cash: uint64 = budget - budget // 20
        base: uint64 = cash * 10000 // 10225
        for attempt: uint256 in range(2):
            if self._spent(base) <= cash:
                break
            base -= 1
        p = min(self._strict(base, 1073000000000000, 30000000000 + base), 793100000000000)
        actual: uint64 = self._muldiv(30000000000, p, 1073000000000000 - p) + 1
        s = self._spent(actual)
        assert s <= cash and cash - s <= 2
        q = min(s + s // 19, budget)
        r = q // 20
        assert q - r == s
        t = a - q
    elif op == 8:
        assert a <= 2 and b >= 500000 and b <= 890000000
        assert c <= 65535 and h <= 16777215 and i <= 16777215
        p = b
        if a == 1:
            assert c * e <= b
        elif a == 2:
            assert e <= 10000
        if a > 0 and d > 0:
            k: uint64 = c
            if g >= f:
                k = min((g - f) // d, c)
            if a == 1:
                p = b - k * e
            else:
                power: uint64 = (10000 - e) * 100000000000000
                p = self._muldiv(b, self._pow_scaled(power, k), 1000000000000000000)
        q = self._ceil(h * h, i, 100000000000)
        r = min(p + q, 890000000)
        s = self._rate(r)
    elif op == 9:
        if f >= a:
            periods: uint64 = e
            if b > 0:
                periods = min((f - a) // b, e)
            p = c + periods * d
    elif op == 10:
        p = a - b - c - d
        q = e - f - g - h
    elif op == 11:
        assert b <= 10485760 and d <= 10485760 and e <= 4294967295
        assert f >= 1 and f <= 2
        p = (128 + b) * e * f
        q = (128 + d) * e * f
        r = convert(c == 0 or c >= q or (b == d and c <= a and a < p), uint64)
    elif op == 12:
        assert a <= 1 and b <= 4294967295 and c <= 4294967295
        assert d >= 32768 and d <= 262144 and d % 1024 == 0
        assert f >= 1 and f <= 65535
        p = min(b, 1400000)
        q = min(c, 67108864)
        r = e
        if a == 0:
            assert c > 0
            if e > 13176245766935:
                r = max_value(uint64)
            else:
                units: uint64 = e * p
                if units > 18446744073708551616:
                    r = 0
                else:
                    r = (units + 999999) // 1000000
        sigfees: uint64 = 5000 * f
        if r > max_value(uint64) - sigfees:
            s = max_value(uint64)
        else:
            s = r + sigfees
    elif op == 13:
        assert a >= 1 and a <= 12 and b <= 16320 and c <= 16320 and d <= 16320
        assert e <= 64 and g <= 1400000 and h <= 67108864
        pages: uint64 = max(1, (h + 32767) // 32768)
        p = a * 720 + b * 2400 + c * 6690 + d * 4800 + e * 300 + min(f, 65535) // 4 + g + pages * 8
        bonus: uint64 = 2500 * (a + b + c + d)
        # This operation explicitly wraps the reward before applying its cap.
        reward: uint64 = min(unsafe_add(i, bonus), 1099511627775)
        q = reward * 1000000 // (p + 1)
    else:
        assert op == 14
        assert a <= 50000000 and b <= 50000000 and c <= 20000000
        assert d <= 4294967295 and e <= 4294967295
        q = a + d
        r = b + e
        s = c + d
        p = convert(q <= 50000000 and r <= 50000000 and s <= 20000000, uint64)

    result: uint64[6] = [1, p, q, r, s, t]
    self.words = [1, convert(p, uint256), convert(q, uint256), convert(r, uint256), convert(s, uint256), convert(t, uint256)]
    return result
