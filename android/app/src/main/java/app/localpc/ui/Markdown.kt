package app.localpc.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import org.commonmark.ext.autolink.AutolinkExtension
import org.commonmark.ext.gfm.strikethrough.Strikethrough
import org.commonmark.ext.gfm.strikethrough.StrikethroughExtension
import org.commonmark.ext.gfm.tables.TableBlock
import org.commonmark.ext.gfm.tables.TableCell
import org.commonmark.ext.gfm.tables.TableRow
import org.commonmark.ext.gfm.tables.TablesExtension
import org.commonmark.node.BlockQuote
import org.commonmark.node.BulletList
import org.commonmark.node.Code
import org.commonmark.node.Emphasis
import org.commonmark.node.FencedCodeBlock
import org.commonmark.node.HardLineBreak
import org.commonmark.node.Heading
import org.commonmark.node.HtmlBlock
import org.commonmark.node.HtmlInline
import org.commonmark.node.Image
import org.commonmark.node.IndentedCodeBlock
import org.commonmark.node.Link
import org.commonmark.node.Node
import org.commonmark.node.OrderedList
import org.commonmark.node.Paragraph
import org.commonmark.node.SoftLineBreak
import org.commonmark.node.StrongEmphasis
import org.commonmark.node.ThematicBreak
import org.commonmark.parser.Parser
import org.commonmark.renderer.text.TextContentRenderer
import org.commonmark.node.Text as Words

/** Разобранный ответ. Куски сравниваются, поэтому при печати перерисовывается только последний. */
@Immutable
sealed interface Block {
    data class Head(val level: Int, val text: AnnotatedString) : Block
    data class Prose(val text: AnnotatedString) : Block
    data class Listing(val language: String, val code: String) : Block
    data class Quote(val blocks: List<Block>) : Block
    data class Points(val start: Int?, val items: List<List<Block>>) : Block
    data class Table(val head: List<AnnotatedString>, val rows: List<List<AnnotatedString>>) : Block
    data object Rule : Block
}

private val extensions = listOf(TablesExtension.create(), StrikethroughExtension.create(), AutolinkExtension.create())
private val parser: Parser by lazy { Parser.builder().extensions(extensions).build() }

/** Без разметки: для уведомлений. */
fun plain(text: String): String = TextContentRenderer.builder().extensions(extensions).build().render(parser.parse(text))

private fun Node.children(): Sequence<Node> = generateSequence(firstChild) { it.next }

fun blocks(text: String, ink: Shades): List<Block> = parser.parse(text).children().toList().mapNotNull { block(it, ink) }

private fun block(node: Node, ink: Shades): Block? = when (node) {
    is Heading -> Block.Head(node.level, inline(node, ink))
    is Paragraph -> Block.Prose(inline(node, ink))
    is FencedCodeBlock -> Block.Listing(node.info.orEmpty().substringBefore(' '), node.literal.orEmpty().trimEnd())
    is IndentedCodeBlock -> Block.Listing("", node.literal.orEmpty().trimEnd())
    is HtmlBlock -> Block.Prose(AnnotatedString(node.literal.orEmpty()))
    is BlockQuote -> Block.Quote(node.children().toList().mapNotNull { block(it, ink) })
    is BulletList -> Block.Points(null, points(node, ink))
    is OrderedList -> Block.Points(node.markerStartNumber ?: 1, points(node, ink))
    is TableBlock -> {
        val rows = node.children().flatMap { it.children() }.filterIsInstance<TableRow>().map { row ->
            row.children().filterIsInstance<TableCell>().map { inline(it, ink) }.toList()
        }.toList()
        rows.firstOrNull()?.let { Block.Table(it, rows.drop(1)) }
    }
    is ThematicBreak -> Block.Rule
    else -> null
}

private fun points(list: Node, ink: Shades) =
    list.children().toList().map { item -> item.children().toList().mapNotNull { block(it, ink) } }

private fun inline(parent: Node, ink: Shades): AnnotatedString = buildAnnotatedString { spell(parent, ink) }

private fun AnnotatedString.Builder.spell(parent: Node, ink: Shades) {
    for (node in parent.children()) {
        when (node) {
            is Words -> append(node.literal)
            is Code -> withStyle(SpanStyle(fontFamily = Mono, fontSize = .86.em, background = ink.raised)) {
                append("\u2009${node.literal}\u2009")
            }
            is StrongEmphasis -> withStyle(SpanStyle(fontWeight = FontWeight(650))) { spell(node, ink) }
            is Emphasis -> withStyle(SpanStyle(fontStyle = FontStyle.Italic)) { spell(node, ink) }
            is Strikethrough -> withStyle(SpanStyle(textDecoration = TextDecoration.LineThrough)) { spell(node, ink) }
            is Link -> {
                val style = SpanStyle(color = ink.link)
                val web = node.destination.startsWith("https://") || node.destination.startsWith("http://")
                if (web) {
                    withLink(LinkAnnotation.Url(node.destination, TextLinkStyles(style))) { spell(node, ink) }
                } else {
                    spell(node, ink)
                }
            }
            is Image -> spell(node, ink)
            is SoftLineBreak, is HardLineBreak -> append('\n')
            is HtmlInline -> append(node.literal)
            else -> spell(node, ink)
        }
    }
}

@Composable
fun Markdown(text: String, modifier: Modifier = Modifier, style: TextStyle = Type.answer) {
    val ink = shades
    val parsed = remember(text, ink) { blocks(text, ink) }
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        parsed.forEach { Piece(it, style) }
    }
}

@Composable
private fun Piece(block: Block, style: TextStyle) {
    when (block) {
        is Block.Prose -> Text(block.text, style = style)
        is Block.Head -> {
            val size = when (block.level) {
                1 -> 24.sp
                2 -> 21.sp
                else -> 18.5.sp
            }
            Text(
                block.text,
                Modifier.padding(top = 6.dp),
                style = style.copy(fontSize = size, lineHeight = size * 1.3f, fontWeight = FontWeight(650)),
            )
        }
        is Block.Listing -> Listing(block)
        is Block.Quote -> Column(Modifier.rail(shades.line, 3.dp).padding(start = 16.dp), Arrangement.spacedBy(10.dp)) {
            block.blocks.forEach { Piece(it, style.copy(color = shades.weak)) }
        }
        is Block.Points -> Column(verticalArrangement = Arrangement.spacedBy(7.dp)) {
            block.items.forEachIndexed { index, item ->
                Row {
                    val sign = block.start?.let { "${it + index}." } ?: "•"
                    Text(sign, Modifier.widthIn(min = 22.dp), style = style, color = shades.weak)
                    Column(Modifier.weight(1f).padding(start = 4.dp), verticalArrangement = Arrangement.spacedBy(7.dp)) {
                        item.forEach { Piece(it, style) }
                    }
                }
            }
        }
        is Block.Table -> Grid(block)
        Block.Rule -> Box(Modifier.padding(vertical = 6.dp).fillMaxWidth().height(1.dp).background(shades.line))
    }
}

@Composable
private fun Listing(block: Block.Listing) {
    val shape = RoundedCornerShape(14.dp)
    Column(Modifier.fillMaxWidth().clip(shape).background(shades.side).border(1.dp, shades.line.copy(alpha = .6f), shape)) {
        Row(Modifier.fillMaxWidth().padding(start = 14.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(block.language.ifEmpty { "код" }, Modifier.weight(1f), style = Type.small, color = shades.weak)
            Copier(block.code, "Скопировать код")
        }
        Box(Modifier.horizontalScroll(rememberScrollState())) {
            Text(block.code, Modifier.padding(start = 14.dp, end = 14.dp, bottom = 14.dp), style = Type.code, softWrap = false)
        }
    }
}

/** Колонки по ширине текста, строки по самой высокой ячейке. Широкая таблица сжимается до экрана, пока целы слова, дальше прокручивается вбок. */
@Composable
private fun Grid(table: Block.Table) {
    val shape = RoundedCornerShape(12.dp)
    val columns = table.head.size
    val rows = listOf(table.head) + table.rows
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val room = constraints.maxWidth
        Layout(
            content = {
                rows.forEachIndexed { row, cells ->
                    repeat(columns) { Cell(cells.getOrNull(it) ?: AnnotatedString(""), row == 0) }
                }
            },
            modifier = Modifier.horizontalScroll(rememberScrollState()).clip(shape).border(1.dp, shades.line, shape),
        ) { cells, _ ->
            val widest = 240.dp.roundToPx()
            val inColumn = List(columns) { column -> rows.indices.map { cells[it * columns + column] } }
            val natural = inColumn.map { texts -> texts.maxOf { it.maxIntrinsicWidth(Constraints.Infinity) }.coerceAtMost(widest) }
            val least = inColumn.mapIndexed { column, texts ->
                texts.maxOf { it.minIntrinsicWidth(Constraints.Infinity) }.coerceAtMost(natural[column])
            }
            val widths = fit(natural, least, room)
            val heights = rows.indices.map { row ->
                widths.indices.maxOf { cells[row * columns + it].minIntrinsicHeight(widths[it]) }
            }
            val ready = cells.mapIndexed { index, cell ->
                cell.measure(Constraints.fixed(widths[index % columns], heights[index / columns]))
            }
            layout(widths.sum(), heights.sum()) {
                var y = 0
                for (row in rows.indices) {
                    var x = 0
                    for (column in 0 until columns) {
                        ready[row * columns + column].place(x, y)
                        x += widths[column]
                    }
                    y += heights[row]
                }
            }
        }
    }
}

/** Делит [room] между колонками: каждой не меньше самого длинного слова, остальное по потребности. */
internal fun fit(natural: List<Int>, least: List<Int>, room: Int): List<Int> {
    val spare = room - least.sum()
    val wish = natural.sum() - least.sum()
    if (natural.sum() <= room || spare < 0) return natural
    return natural.zip(least) { full, word -> word + (full - word) * spare / wish }
}

@Composable
private fun Cell(text: AnnotatedString, head: Boolean) {
    val line = shades.line.copy(alpha = .6f)
    Box(
        Modifier
            .background(if (head) shades.raised else shades.back)
            .drawBehind { drawLine(line, Offset(0f, size.height), Offset(size.width, size.height), 1.dp.toPx()) }
            .padding(horizontal = 12.dp, vertical = 9.dp),
    ) { Text(text, style = if (head) Type.label else Type.small.copy(color = shades.text)) }
}
