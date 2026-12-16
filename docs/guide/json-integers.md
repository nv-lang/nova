# JSON integers and digests

In Oracle 0.1.18, `std.encoding.serde` writes all `int` and `u64` values
as exact decimal numbers. For readers using binary64, set
`json_encode(dto, safe_integers: true)`. Values outside ±9007199254740991
then return `SerLossyInteger`, including in nested records and arrays.
Use this option to preserve the earlier rejection behavior.

To send a number as a string, put `#serde(as_string)` on its field.

```nova
#impl(Serialize + Deserialize)
type DecimalFields value {
    #serde(as_string)
    ro id u64
    #serde(as_string)
    ro delta int
}
```

```json
{"id":"18446744073709551615","delta":"-9223372036854775808"}
```

Use `dto.id` and `dto.delta` as ordinary numbers. The field attribute applies
to `int` and `u64`. Keep `IntString` and `U64String` for standalone values
and collection elements, where `.value` gives the number. Decoding
rejects leading zeros, a plus sign, negative zero and overflow.

For a new digest format, hash the UTF-8 bytes returned by `json_canonical(dto)`.
Nova v1 sorts object keys recursively in Nova string order and keeps array order.
It uses compact JSON escaping, preserves integers and rejects floats.
Record the profile version alongside the digest. This is not RFC 8785.
