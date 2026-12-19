package com.arakun.wear

import androidx.concurrent.futures.ResolvableFuture
import androidx.core.content.ContextCompat
import androidx.wear.protolayout.ActionBuilders
import androidx.wear.protolayout.ColorBuilders.argb
import androidx.wear.protolayout.DimensionBuilders.dp
import androidx.wear.protolayout.DimensionBuilders.expand
import androidx.wear.protolayout.DimensionBuilders.sp
import androidx.wear.protolayout.LayoutElementBuilders
import androidx.wear.protolayout.ModifiersBuilders
import androidx.wear.protolayout.ResourceBuilders
import androidx.wear.protolayout.TimelineBuilders
import androidx.wear.tiles.RequestBuilders
import androidx.wear.tiles.TileBuilders
import androidx.wear.tiles.TileService
import com.google.common.util.concurrent.ListenableFuture

/**
 * The first session that waits and what it asks, with Open, from what the
 * watch kept (Kept.snapshot). Phone asks for a new one when what it shows
 * changes; it never refreshes on its own.
 */
class SessionsTileService : TileService() {
  override fun onTileRequest(request: RequestBuilders.TileRequest): ListenableFuture<TileBuilders.Tile> {
    val view = tile(Kept(PrefsStore(this)).snapshot())
    val tile = TileBuilders.Tile.Builder()
      .setResourcesVersion(RESOURCES)
      .setTileTimeline(TimelineBuilders.Timeline.fromLayoutElement(layout(view)))
      .build()
    return done(tile)
  }

  override fun onTileResourcesRequest(request: RequestBuilders.ResourcesRequest): ListenableFuture<ResourceBuilders.Resources> =
    done(ResourceBuilders.Resources.Builder().setVersion(RESOURCES).build())

  private fun color(id: Int) = argb(ContextCompat.getColor(this, id))

  /** Starts the app, on session `id` when there is one. */
  private fun launch(clickId: String, id: String?): ModifiersBuilders.Clickable {
    val activity = ActionBuilders.AndroidActivity.Builder()
      .setPackageName(packageName)
      .setClassName(MainActivity::class.java.name)
    if (id != null) activity.addKeyToExtraMapping(MainActivity.EXTRA_SESSION, ActionBuilders.AndroidStringExtra.Builder().setValue(id).build())
    return ModifiersBuilders.Clickable.Builder()
      .setId(clickId)
      .setOnClick(ActionBuilders.LaunchAction.Builder().setAndroidActivity(activity.build()).build())
      .build()
  }

  private fun text(words: String, size: Float, colorId: Int, maxLines: Int = 1, bold: Boolean = false): LayoutElementBuilders.Text {
    val style = LayoutElementBuilders.FontStyle.Builder().setSize(sp(size)).setColor(color(colorId))
    if (bold) style.setWeight(LayoutElementBuilders.FONT_WEIGHT_BOLD)
    return LayoutElementBuilders.Text.Builder()
      .setText(words)
      .setMaxLines(maxLines)
      .setOverflow(LayoutElementBuilders.TEXT_OVERFLOW_ELLIPSIZE)
      .setMultilineAlignment(LayoutElementBuilders.TEXT_ALIGN_CENTER)
      .setFontStyle(style.build())
      .build()
  }

  private fun layout(view: TileView): LayoutElementBuilders.LayoutElement {
    // A tap anywhere opens the app, on the waiting session when there is one.
    val column = LayoutElementBuilders.Column.Builder()
      .setWidth(expand())
      .setHorizontalAlignment(LayoutElementBuilders.HORIZONTAL_ALIGN_CENTER)
      .setModifiers(
        ModifiersBuilders.Modifiers.Builder()
          .setClickable(launch("tile", view.open))
          .setPadding(ModifiersBuilders.Padding.Builder().setStart(dp(20f)).setEnd(dp(20f)).build())
          .build(),
      )
      .addContent(text(view.headline, 12f, R.color.accent, bold = true))
    view.title?.let { column.addContent(spacer(3f)).addContent(text(it, 15f, R.color.text, maxLines = 2, bold = true)) }
    view.detail?.let { column.addContent(spacer(2f)).addContent(text(it, 13f, R.color.text_subtle)) }
    view.open?.let { id -> column.addContent(spacer(8f)).addContent(openButton(id)) }
    // Centered on the round screen.
    return LayoutElementBuilders.Box.Builder()
      .setWidth(expand())
      .setHeight(expand())
      .addContent(column.build())
      .build()
  }

  private fun openButton(id: String): LayoutElementBuilders.LayoutElement =
    LayoutElementBuilders.Box.Builder()
      .setModifiers(
        ModifiersBuilders.Modifiers.Builder()
          .setClickable(launch("open", id))
          .setBackground(
            ModifiersBuilders.Background.Builder()
              .setColor(color(R.color.accent))
              .setCorner(ModifiersBuilders.Corner.Builder().setRadius(dp(16f)).build())
              .build(),
          )
          .setPadding(
            ModifiersBuilders.Padding.Builder()
              .setStart(dp(18f))
              .setEnd(dp(18f))
              .setTop(dp(7f))
              .setBottom(dp(7f))
              .build(),
          )
          .setSemantics(
            ModifiersBuilders.Semantics.Builder()
              .setRole(ModifiersBuilders.SEMANTICS_ROLE_BUTTON)
              .setContentDescription(Strings.OPEN)
              .build(),
          )
          .build(),
      )
      .addContent(text(Strings.OPEN, 14f, R.color.on_accent, bold = true))
      .build()

  private fun spacer(height: Float) = LayoutElementBuilders.Spacer.Builder().setHeight(dp(height)).build()

  private fun <T> done(value: T): ListenableFuture<T> = ResolvableFuture.create<T>().apply { set(value) }

  private companion object {
    const val RESOURCES = "1"
  }
}
