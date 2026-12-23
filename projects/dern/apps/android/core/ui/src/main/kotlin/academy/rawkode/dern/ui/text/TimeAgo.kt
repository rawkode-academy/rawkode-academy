package academy.rawkode.dern.ui.text

import android.text.format.DateUtils

/** When [seconds] (Unix time) was, seen from [now] (milliseconds): "just now", "10 minutes ago", "Yesterday". */
fun timeAgo(seconds: Long, now: Long = System.currentTimeMillis()): String {
    val then = seconds * DateUtils.SECOND_IN_MILLIS
    if (now - then in 0 until DateUtils.MINUTE_IN_MILLIS) return "just now"
    return DateUtils.getRelativeTimeSpanString(then, now, DateUtils.MINUTE_IN_MILLIS).toString()
}
