package academy.rawkode.dern.security

/**
 * A secret the user typed (a passphrase, a backup password), held as a
 * `CharArray` so it can be overwritten once used, unlike a `String`.
 *
 * It becomes a `String` only at the UniFFI boundary, inside [use], and the
 * characters are wiped when [use] returns or throws. The type never prints
 * its contents: [toString] names only the length class.
 */
class SecretInput private constructor(private var characters: CharArray?) : AutoCloseable {
    /** The number of characters, or 0 once [wipe]d. */
    val length: Int
        get() = characters?.size ?: 0

    /** True when nothing was typed or the secret was [wipe]d. */
    val isEmpty: Boolean
        get() = length == 0

    /** True once [wipe] ran; the secret can no longer be read. */
    val isWiped: Boolean
        get() = characters == null

    /**
     * Runs [block] with the characters and wipes them afterwards, whatever
     * [block] does. A secret can be used once.
     */
    fun <T> use(block: (CharArray) -> T): T {
        val current = checkNotNull(characters) { "the secret was already used or wiped" }
        try {
            return block(current)
        } finally {
            wipe()
        }
    }

    /**
     * Whether [other] holds the same characters, as a new passphrase and its
     * confirmation must. Neither secret is used up or copied, and the
     * comparison takes the same time wherever the first difference is. A
     * wiped secret matches nothing.
     */
    fun sameCharactersAs(other: SecretInput): Boolean {
        val mine = characters ?: return false
        val theirs = other.characters ?: return false
        if (mine.size != theirs.size) return false
        var difference = 0
        for (index in mine.indices) difference = difference or (mine[index].code xor theirs[index].code)
        return difference == 0
    }

    /** Overwrites the characters and drops them. Safe to call more than once. */
    fun wipe() {
        characters?.fill('\u0000')
        characters = null
    }

    /** Same as [wipe], so a secret can sit in a `use` block. */
    override fun close() = wipe()

    override fun toString(): String = "SecretInput(${if (isWiped) "wiped" else "$length characters"})"

    companion object {
        /**
         * Takes ownership of [characters]: the caller must not keep or reuse
         * the array, because [wipe] overwrites it.
         */
        fun adopt(characters: CharArray): SecretInput = SecretInput(characters)

        /** A secret with no characters. */
        fun empty(): SecretInput = SecretInput(CharArray(0))
    }
}
