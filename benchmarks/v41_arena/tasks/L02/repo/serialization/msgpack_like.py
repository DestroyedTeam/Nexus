"""A tiny, dependency-free binary codec with a MessagePack-flavoured layout.

This is deliberately small and self-contained; it supports the handful of
primitive types the service needs to move between processes.
"""

import struct

_NIL = 0xC0
_TRUE = 0xC3
_FALSE = 0xC2
_INT8 = 0xD0
_INT16 = 0xD1
_INT32 = 0xD2
_INT64 = 0xD3
_FLOAT64 = 0xCB
_STR8 = 0xD9
_STR16 = 0xDA
_STR32 = 0xDB
_ARR16 = 0xDC
_MAP16 = 0xDE


def _encode(obj, out: bytearray) -> None:
    if obj is None:
        out.append(_NIL)
    elif obj is True:
        out.append(_TRUE)
    elif obj is False:
        out.append(_FALSE)
    elif isinstance(obj, int):
        if -128 <= obj <= 127:
            out.append(_INT8)
            out += struct.pack(">b", obj)
        elif -32768 <= obj <= 32767:
            out.append(_INT16)
            out += struct.pack(">h", obj)
        elif -2147483648 <= obj <= 2147483647:
            out.append(_INT32)
            out += struct.pack(">i", obj)
        else:
            out.append(_INT64)
            out += struct.pack(">q", obj)
    elif isinstance(obj, float):
        out.append(_FLOAT64)
        out += struct.pack(">d", obj)
    elif isinstance(obj, str):
        data = obj.encode("utf-8")
        if len(data) <= 0xFF:
            out.append(_STR8)
            out += struct.pack(">B", len(data))
        elif len(data) <= 0xFFFF:
            out.append(_STR16)
            out += struct.pack(">H", len(data))
        else:
            out.append(_STR32)
            out += struct.pack(">I", len(data))
        out += data
    elif isinstance(obj, (list, tuple)):
        out.append(_ARR16)
        out += struct.pack(">H", len(obj))
        for item in obj:
            _encode(item, out)
    elif isinstance(obj, dict):
        out.append(_MAP16)
        out += struct.pack(">H", len(obj))
        for key, value in obj.items():
            _encode(key, out)
            _encode(value, out)
    else:
        raise TypeError(f"unsupported type: {type(obj).__name__}")


def pack(obj) -> bytes:
    out = bytearray()
    _encode(obj, out)
    return bytes(out)


def unpack(raw: bytes):
    if not raw:
        raise ValueError("empty buffer")
    value, _offset = _decode(raw, 0)
    return value


def _decode(buf: bytes, offset: int):
    tag = buf[offset]
    offset += 1
    if tag == _NIL:
        return None, offset
    if tag == _TRUE:
        return True, offset
    if tag == _FALSE:
        return False, offset
    if tag == _INT8:
        return struct.unpack_from(">b", buf, offset)[0], offset + 1
    if tag == _INT16:
        return struct.unpack_from(">h", buf, offset)[0], offset + 2
    if tag == _INT32:
        return struct.unpack_from(">i", buf, offset)[0], offset + 4
    if tag == _INT64:
        return struct.unpack_from(">q", buf, offset)[0], offset + 8
    if tag == _FLOAT64:
        return struct.unpack_from(">d", buf, offset)[0], offset + 8
    if tag == _STR8:
        n = buf[offset]
        offset += 1
        return buf[offset : offset + n].decode("utf-8"), offset + n
    if tag == _STR16:
        n = struct.unpack_from(">H", buf, offset)[0]
        offset += 2
        return buf[offset : offset + n].decode("utf-8"), offset + n
    if tag == _STR32:
        n = struct.unpack_from(">I", buf, offset)[0]
        offset += 4
        return buf[offset : offset + n].decode("utf-8"), offset + n
    if tag == _ARR16:
        n = struct.unpack_from(">H", buf, offset)[0]
        offset += 2
        items = []
        for _ in range(n):
            item, offset = _decode(buf, offset)
            items.append(item)
        return items, offset
    if tag == _MAP16:
        n = struct.unpack_from(">H", buf, offset)[0]
        offset += 2
        mapping = {}
        for _ in range(n):
            key, offset = _decode(buf, offset)
            value, offset = _decode(buf, offset)
            mapping[key] = value
        return mapping, offset
    raise ValueError(f"unknown tag: {tag}")
