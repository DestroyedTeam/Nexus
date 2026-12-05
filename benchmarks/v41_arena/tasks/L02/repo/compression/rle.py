"""Run-length encoding for bytes."""


def rle_encode(data: bytes) -> bytes:
    """Encode ``data`` as ``(count, byte)`` pairs of single bytes.

    Each run is capped at 255 to keep counts within a single byte.
    """
    if not data:
        return b""
    out = bytearray()
    i = 0
    n = len(data)
    while i < n:
        byte = data[i]
        run = 1
        while i + run < n and data[i + run] == byte and run < 255:
            run += 1
        out.append(run)
        out.append(byte)
        i += run
    return bytes(out)


def rle_decode(data: bytes) -> bytes:
    """Decode the output of ``rle_encode``."""
    if not data:
        return b""
    if len(data) % 2 != 0:
        raise ValueError("RLE data must have even length")
    out = bytearray()
    for i in range(0, len(data), 2):
        count = data[i]
        byte = data[i + 1]
        out.extend([byte] * count)
    return bytes(out)
