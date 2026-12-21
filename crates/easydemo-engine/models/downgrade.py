# Rewrite an ONNX model for older runtimes: IR 7, opset 13, HardSwish(x) as x * HardSigmoid(x, 1/6, 0.5).
import sys, struct
def varint(b, i):
    r = s = 0
    while True:
        c = b[i]; i += 1; r |= (c & 127) << s; s += 7
        if c < 128: return r, i
def fields(b):
    i = 0; out = []
    while i < len(b):
        s = i; k, i = varint(b, i); f, t = k >> 3, k & 7
        if t == 0: v, i = varint(b, i)
        elif t == 2: n, i = varint(b, i); v = b[i:i+n]; i += n
        elif t == 5: v = b[i:i+4]; i += 4
        elif t == 1: v = b[i:i+8]; i += 8
        out.append((f, t, v, b[s:i]))
    return out
def enc_varint(n):
    o = bytearray()
    while True:
        c = n & 127; n >>= 7
        if n: o.append(c | 128)
        else: o.append(c); return bytes(o)
def key(f, t): return enc_varint(f << 3 | t)
def ln(f, b): return key(f, 2) + enc_varint(len(b)) + b
def vi(f, n): return key(f, 0) + enc_varint(n)
def fl(f, x): return key(f, 5) + struct.pack('<f', x)
model = fields(open(sys.argv[1], 'rb').read())
out = b''
swaps = 0
for f, t, v, raw in model:
    if f == 1: out += vi(1, 7)
    elif f == 8: out += ln(8, b''.join(r if ff != 2 else vi(2, 13) for ff, tt, vv, r in fields(v)))
    elif f == 7:
        g = b''
        for gf, gt, gv, graw in fields(v):
            nf = fields(gv) if gf == 1 else None
            if gf == 1 and [x for x in nf if x[0] == 4][0][2] == b'HardSwish':
                x = [n[2] for n in nf if n[0] == 1][0]; y = [n[2] for n in nf if n[0] == 2][0]
                tmp = y + b'_hardsigmoid'
                g += ln(1, ln(1, x) + ln(2, tmp) + ln(4, b'HardSigmoid')
                        + ln(5, ln(1, b'alpha') + fl(2, 1 / 6) + vi(20, 1)) + ln(5, ln(1, b'beta') + fl(2, 0.5) + vi(20, 1)))
                g += ln(1, ln(1, x) + ln(1, tmp) + ln(2, y) + ln(4, b'Mul'))
                swaps += 1
            else: g += graw
        out += ln(7, g)
    else: out += raw
open(sys.argv[2], 'wb').write(out)
print("replaced", swaps, "HardSwish")
