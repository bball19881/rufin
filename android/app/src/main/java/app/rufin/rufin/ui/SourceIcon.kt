package app.rufin.rufin.ui

import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import app.rufin.rufin.core.sourceKindIconName
import app.rufin.rufin.shared.rufin_core.SourceSummary

/** A source kind's icon, as core names it; a kind Rufin does not know shows a server. */
@Composable
internal fun SourceIcon(kind: String, modifier: Modifier = Modifier.size(24.dp)) =
    DetailLinkIcon(sourceKindIconName(kind) ?: "rufin-network-server-symbolic", modifier)

/** A configured source's icon: its kind's. */
@Composable
internal fun SourceIcon(source: SourceSummary, modifier: Modifier = Modifier.size(24.dp)) =
    SourceIcon(source.kind, modifier)
