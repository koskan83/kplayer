package app.kplayer

import java.text.Normalizer

private val parts = Regex("""\d+|\D+""")

/** The order in which 2 comes before 10. */
fun naturalOrder(a: String, b: String): Int {
    val (left, right) = parts.findAll(a.lowercase()).toList() to parts.findAll(b.lowercase()).toList()
    for ((x, y) in left.zip(right)) {
        val (p, q) = x.value.toBigIntegerOrNull() to y.value.toBigIntegerOrNull()
        val order = if (p != null && q != null) p.compareTo(q) else x.value.compareTo(y.value)
        if (order != 0) return order
    }
    return left.size - right.size
}

/** Whether the names first differ in a number, like episodes do. Only then one follows the other by itself. */
fun isSequel(current: String, next: String): Boolean {
    val (a, b) = current.zip(next).firstOrNull { (a, b) -> a != b } ?: return false
    return a.isDigit() && b.isDigit()
}

private val accents = Regex("""\p{Mn}+""")

/** Without accents and capitals, the way people type when they search. */
fun plain(text: String) = Normalizer.normalize(text, Normalizer.Form.NFD).replace(accents, "").lowercase().replace('ς', 'σ')

/** Whether a name has all the words, in any order. */
fun matches(name: String, term: String): Boolean {
    val words = plain(term).split(' ').filter { it.isNotEmpty() }
    return words.isNotEmpty() && plain(name).let { inside -> words.all { it in inside } }
}

fun toggled(all: Set<String>, one: String) = if (one in all) all - one else all + one
