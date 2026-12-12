package academy.rawkode.sough

internal fun browseOffset(page: Int, size: Int): Int =
    (page.coerceAtLeast(0).toLong() * size).coerceAtMost(Int.MAX_VALUE.toLong()).toInt()

internal fun AutoEpisodeRecord.browseSubtitle(): String {
    val duration = durationMs ?: 0L
    val position = positionMs.coerceAtLeast(0L)
    val status = when {
        isPlayed -> "Played"
        duration > position -> {
            val minutes = 1 + (duration - position - 1) / 60_000
            val time = when {
                minutes < 60 -> "$minutes min"
                minutes % 60 == 0L -> "${minutes / 60} hr"
                else -> "${minutes / 60} hr ${minutes % 60} min"
            }
            if (position > 0) "$time left" else time
        }
        position > 0 -> "In progress"
        else -> ""
    }
    return listOf(feedTitle, status).filter { it.isNotBlank() }.joinToString(" · ")
}
