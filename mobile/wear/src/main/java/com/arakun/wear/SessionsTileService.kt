package com.arakun.wear

import androidx.concurrent.futures.ResolvableFuture
import androidx.core.content.ContextCompat
import androidx.wear.protolayout.ActionBuilders
import androidx.wear.protolayout.ColorBuilders.argb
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
 * How many sessions need you, from what the watch kept (Kept.waiting). Phone
 * asks for a new one when the count changes; it never refreshes on its own.
 */
class SessionsTileService : TileService() {
  override fun onTileRequest(request: RequestBuilders.TileRequest): ListenableFuture<TileBuilders.Tile> {
    val count = Kept(PrefsStore(this)).waiting
    val tile = TileBuilders.Tile.Builder()
      .setResourcesVersion(RESOURCES)
      .setTileTimeline(TimelineBuilders.Timeline.fromLayoutElement(layout(count)))
      .build()
    return done(tile)
  }

  override fun onTileResourcesRequest(request: RequestBuilders.ResourcesRequest): ListenableFuture<ResourceBuilders.Resources> =
    done(ResourceBuilders.Resources.Builder().setVersion(RESOURCES).build())

  private fun layout(count: Int): LayoutElementBuilders.LayoutElement {
    val accent = ContextCompat.getColor(this, R.color.accent)
    val text = ContextCompat.getColor(this, R.color.text)
    // A tap opens the app on its list.
    val open = ModifiersBuilders.Clickable.Builder()
      .setId("open")
      .setOnClick(
        ActionBuilders.LaunchAction.Builder()
          .setAndroidActivity(ActionBuilders.AndroidActivity.Builder().setPackageName(packageName).setClassName(MainActivity::class.java.name).build())
          .build(),
      )
      .build()
    return LayoutElementBuilders.Column.Builder()
      .setModifiers(ModifiersBuilders.Modifiers.Builder().setClickable(open).build())
      .addContent(
        LayoutElementBuilders.Text.Builder()
          .setText(count.toString())
          .setFontStyle(LayoutElementBuilders.FontStyle.Builder().setSize(sp(40f)).setColor(argb(accent)).build())
          .build(),
      )
      .addContent(
        LayoutElementBuilders.Text.Builder()
          .setText(Strings.waiting(count))
          .setMaxLines(2)
          .setFontStyle(LayoutElementBuilders.FontStyle.Builder().setSize(sp(14f)).setColor(argb(text)).build())
          .build(),
      )
      .build()
  }

  private fun <T> done(value: T): ListenableFuture<T> = ResolvableFuture.create<T>().apply { set(value) }

  private companion object {
    const val RESOURCES = "1"
  }
}
