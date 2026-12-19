package com.arakun.widgets

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.view.View
import android.widget.RemoteViews

/**
 * The home screen widget: the sessions that need you, then the rest, each
 * row a link to its session. It draws the list the app keeps
 * (ArakunWidgetsModule, src/widgets) and never refreshes on its own.
 */
class SessionsWidget : AppWidgetProvider() {
  override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
    for (id in ids) draw(context, manager, id)
  }

  // Resized: fewer or more rows.
  override fun onAppWidgetOptionsChanged(context: Context, manager: AppWidgetManager, id: Int, options: Bundle) {
    draw(context, manager, id)
  }

  companion object {
    private const val PREFS = "arakun_widgets"
    private const val KEY = "snapshot"

    /** The list kept last, as JSON; null before the first. */
    fun kept(context: Context): String? = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(KEY, null)

    /** Keeps `json` and redraws every Arakun widget on the home screen. */
    fun keep(context: Context, json: String) {
      context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putString(KEY, json).apply()
      val manager = AppWidgetManager.getInstance(context) ?: return
      for (id in manager.getAppWidgetIds(ComponentName(context, SessionsWidget::class.java))) draw(context, manager, id)
    }

    private fun draw(context: Context, manager: AppWidgetManager, id: Int) {
      val model = WidgetModel(kept(context))
      val views = RemoteViews(context.packageName, R.layout.arakun_widget)
      views.setTextViewText(R.id.arakun_widget_header, model.header)
      views.setTextViewText(R.id.arakun_widget_computer, model.computer.orEmpty())
      // A tap outside the rows opens what waits first, or the app.
      views.setOnClickPendingIntent(android.R.id.background, open(context, model.url, id * (MOST_ROWS + 1)))
      views.removeAllViews(R.id.arakun_widget_rows)
      val message = when {
        model.signedOut -> WidgetWords.SIGN_IN_HERE
        model.rows.isEmpty() -> model.title
        else -> null
      }
      if (message != null) {
        views.setViewVisibility(R.id.arakun_widget_rows, View.GONE)
        views.setViewVisibility(R.id.arakun_widget_message, View.VISIBLE)
        views.setTextViewText(R.id.arakun_widget_message, message)
        val detail = if (model.signedOut) null else model.detail
        views.setViewVisibility(R.id.arakun_widget_detail, if (detail == null) View.GONE else View.VISIBLE)
        views.setTextViewText(R.id.arakun_widget_detail, detail.orEmpty())
      } else {
        views.setViewVisibility(R.id.arakun_widget_rows, View.VISIBLE)
        views.setViewVisibility(R.id.arakun_widget_message, View.GONE)
        views.setViewVisibility(R.id.arakun_widget_detail, View.GONE)
        val options = manager.getAppWidgetOptions(id)
        // The height in portrait, where most home screens are used.
        val height = options.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT).takeIf { it > 0 }
          ?: options.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_HEIGHT).takeIf { it > 0 }
          ?: 110
        model.rows.take(rowsFor(height)).forEachIndexed { i, row ->
          views.addView(R.id.arakun_widget_rows, rowViews(context, row, id * (MOST_ROWS + 1) + i + 1))
        }
      }
      manager.updateAppWidget(id, views)
    }

    private fun rowViews(context: Context, row: Row, request: Int): RemoteViews {
      val views = RemoteViews(context.packageName, R.layout.arakun_widget_row)
      val title = row.title.ifEmpty { WidgetWords.UNTITLED }
      views.setTextViewText(R.id.arakun_row_title, title)
      when (row.status) {
        Status.NeedsInput -> views.setImageViewResource(R.id.arakun_row_mark, R.drawable.arakun_mark_needs)
        Status.Error -> views.setImageViewResource(R.id.arakun_row_mark, R.drawable.arakun_mark_failed)
        Status.Working -> views.setImageViewResource(R.id.arakun_row_mark, R.drawable.arakun_mark_working)
        // A done session has no mark, and keeps its place so the titles line up.
        Status.Idle -> views.setViewVisibility(R.id.arakun_row_mark, View.INVISIBLE)
      }
      val note = note(row)
      if (note != null) {
        val view = when (note.tone) {
          Tone.Asks -> R.id.arakun_row_asks
          Tone.Failed -> R.id.arakun_row_failed
          Tone.Working -> R.id.arakun_row_working
        }
        views.setViewVisibility(view, View.VISIBLE)
        views.setTextViewText(view, note.text)
      }
      views.setContentDescription(R.id.arakun_row, listOfNotNull(title, note?.text).joinToString(", "))
      views.setOnClickPendingIntent(R.id.arakun_row, open(context, WidgetModel.url(row.id), request))
      return views
    }

    /** Opens `url` in the app, which routes `arakun://s/<id>` to that session. */
    private fun open(context: Context, url: String, request: Int): PendingIntent {
      val intent = Intent(Intent.ACTION_VIEW, Uri.parse(url)).setPackage(context.packageName).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
      return PendingIntent.getActivity(context, request, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }
  }
}
