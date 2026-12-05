"""A compact LZW implementation for byte streams."""

from struct import pack, unpack


def lzw_compress(data: bytes, max_bits: int = 16) -> bytes:
    """Compress ``data`` using LZW, emitting 16-bit codes."""
    if not data:
        return b""
    table = {bytes([i]): i for i in range(256)}
    next_code = 256
    max_code = (1 << max_bits) - 1
    out = bytearray()

    current = b""
    for byte in data:
        combined = current + bytes([byte])
        if combined in table:
            current = combined
        else:
            out += pack(">H", table[current])
            if next_code <= max_code:
                table[combined] = next_code
                next_code += 1
            current = bytes([byte])
    if current:
        out += pack(">H", table[current])
    return bytes(out)


def lzw_decompress(data: bytes, max_bits: int = 16) -> bytes:
    """Decompress the output of ``lzw_compress``."""
    if not data:
        return b""
    if len(data) % 2 != 0:
        raise ValueError("LZW data must have even length")
    codes = [unpack(">H", data[i : i + 2])[0] for i in range(0, len(data), 2)]

    table = {i: bytes([i]) for i in range(256)}
    next_code = 256
    max_code = (1 << max_bits) - 1

    out = bytearray()
    previous = table[codes[0]]
    out += previous
    for code in codes[1:]:
        if code in table:
            entry = table[code]
        elif code == next_code:
            entry = previous + previous[:1]
        else:
            raise ValueError(f"invalid LZW code: {code}")
        out += entry
        if next_code <= max_code:
            table[next_code] = previous + entry[:1]
            next_code += 1
        previous = entry
    return bytes(out)
