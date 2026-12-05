package com.arakun.kit

/**
 * `x.arakun.dev` and `x.arakun.ai` are one server (docs/adr/0008): compare
 * hosts and origins by their [canonical] form. Relay label hosts
 * (`<label>.arakun.dev`) only tell old apps to update, so they keep their name.
 */
object ArakunHost {
    private val MOVED = setOf("www", "app", "artifacts", "canvas", "teams", "doop")

    /**
     * `origin` (or a bare host, or a URL) with its scheme and host in lower
     * case, without a trailing `/` or `:443`, and an Arakun host under
     * `arakun.ai`. Anything else comes back otherwise unchanged.
     */
    fun canonical(origin: String): String {
        val s = origin.trim()
        val schemeEnd = s.indexOf("://")
        val scheme = if (schemeEnd >= 0) s.substring(0, schemeEnd + 3).lowercase() else ""
        val rest = s.substring(scheme.length)
        val end = rest.indexOfFirst { it == '/' || it == '?' || it == '#' }.let { if (it < 0) rest.length else it }
        val path = rest.substring(end).let { if (it == "/") "" else it }
        val host = rest.substring(0, end).lowercase().let { if (scheme == "http://") it else it.removeSuffix(":443") }
        return scheme + alias(host) + path
    }

    /** Whether `a` and `b` name the same server. */
    fun same(a: String, b: String): Boolean = canonical(a) == canonical(b)

    private fun alias(host: String): String = when {
        host == "arakun.dev" -> "arakun.ai"
        host.endsWith(".arakun.dev") && host.removeSuffix(".arakun.dev") in MOVED ->
            host.removeSuffix(".dev") + ".ai"
        else -> host
    }
}
