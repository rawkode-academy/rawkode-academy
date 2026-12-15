package test

import "tartan.rawkode.academy/types"

short:     types.#ShortText & {maxLength: 2, default: "é🐙"}
long:      types.#LongText & {maxLength: 3, default: "a\nb"}
implicit:  types.#ShortText & {default: "No local limit"}
noDefault: types.#LongText & {maxLength: 1}
