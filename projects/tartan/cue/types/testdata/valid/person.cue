package test

import "tartan.rawkode.academy/types"

p: types.#Person & {label: "Owner", default: "did:plc:abcdefghijklmnopqrstuvwx"}
web: types.#Person & {default: "did:web:rawkode.dev"}
none: types.#Person
account: types.#Person & {default: "acct_01jdzx3v6q8k9m2n4p5r7s8t9w"}
