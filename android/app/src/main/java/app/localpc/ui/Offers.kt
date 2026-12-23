package app.localpc.ui

import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import app.localpc.Session
import app.localpc.data.Offer

/** Что можно сделать с законченной задачей. */
@Composable
internal fun Offered(offer: Offer, session: Session, free: Boolean) {
    var asking by rememberSaveable(offer.task) { mutableStateOf(false) }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (offer.files > 0 || offer.teach) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (offer.files > 0) Chip("Вернуть как было", Icons.ArrowCounterClockwise, free) { asking = true }
                if (offer.teach) Chip("Запомнить, как это делать", Icons.PuzzlePiece, free) { session.teach() }
            }
        }
        if (offer.done) Text("Файлы этой задачи возвращены", style = Type.small, color = shades.weak)
        if (offer.note.isNotEmpty()) Text(offer.note, style = Type.small, color = shades.weak)
    }
    if (asking) {
        val about = "Файлы на компьютере станут такими, какими были до этой задачи. Сколько их: ${offer.files}."
        Dialog(
            "Вернуть как было?",
            listOf(about, offer.note).filter { it.isNotEmpty() }.joinToString("\n\n"),
            "Вернуть",
            { session.undo(offer.task) },
        ) { asking = false }
    }
}

@Composable
private fun Chip(name: String, icon: ImageVector, enabled: Boolean, onClick: () -> Unit) {
    Row(
        Modifier
            .clip(CircleShape)
            .border(1.dp, shades.line, CircleShape)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .heightIn(min = 44.dp)
            .alpha(if (enabled) 1f else .5f)
            .padding(horizontal = 15.dp, vertical = 9.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Glyph(icon, 17.dp, shades.weak)
        Text(name, style = Type.small)
    }
}
