# JSON integers and digests

In Oracle 0.1.18, `std.encoding.serde` writes all `int` and `u64` values
as exact decimal numbers. For readers using binary64, set
`json_encode(dto, safe_integers: true)`. Values outside ±9007199254740991
then return `SerLossyInteger`, including in nested records and arrays.
Use this option to preserve the earlier rejection behavior.

For an ID that must always be a string, declare the wire type explicitly.

```nova
#impl(Serialize + Deserialize)
type DecimalFields value { ro id U64String, ro delta IntString }
```

```json
{"id":"18446744073709551615","delta":"-9223372036854775808"}
```

Read the numbers through `dto.id.value` and `dto.delta.value`. Decoding
rejects leading zeros, a plus sign, negative zero and overflow.

For a new digest format, hash the UTF-8 bytes returned by `json_canonical(dto)`.
Nova v1 sorts object keys recursively in Nova string order and keeps array order.
It uses compact JSON escaping, preserves integers and rejects floats.
Record the profile version alongside the digest. This is not RFC 8785.
