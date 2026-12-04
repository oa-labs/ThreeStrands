package app.threestrands.mail

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.content.res.Configuration
import android.net.Uri
import android.view.View
import android.widget.RemoteViews
import androidx.core.content.ContextCompat

class TaskWidgetProvider : AppWidgetProvider() {

    companion object {
        const val ACTION_REFRESH = "app.threestrands.mail.action.WIDGET_REFRESH"
        const val EXTRA_WIDGET_ID = "widget_id"

        @JvmStatic
        fun refreshAll(context: Context) {
            val manager = AppWidgetManager.getInstance(context)
            val ids = manager.getAppWidgetIds(
                ComponentName(context, TaskWidgetProvider::class.java)
            )
            for (id in ids) {
                updateWidget(context, manager, id)
                manager.notifyAppWidgetViewDataChanged(id, R.id.widget_list)
            }
        }

        @JvmStatic
        fun refreshWidget(context: Context, widgetId: Int) {
            val manager = AppWidgetManager.getInstance(context)
            updateWidget(context, manager, widgetId)
            manager.notifyAppWidgetViewDataChanged(widgetId, R.id.widget_list)
        }

        private fun activityPendingIntent(
            context: Context,
            requestCode: Int,
            actionName: String,
            widgetId: Int
        ): PendingIntent {
            val intent = Intent(context, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_NEW_TASK or
                    Intent.FLAG_ACTIVITY_CLEAR_TOP or
                    Intent.FLAG_ACTIVITY_SINGLE_TOP
                putExtra("widget_action", actionName)
                putExtra("widget_id", widgetId)
            }
            return PendingIntent.getActivity(
                context,
                requestCode,
                intent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
            )
        }

        private fun updateWidget(
            context: Context,
            manager: AppWidgetManager,
            widgetId: Int
        ) {
            val prefs = WidgetPrefs.get(context)
            val filter = prefs.getFilter(widgetId)
            val isNight = prefs.isNight(context, widgetId)
            val showIcon = prefs.getShowIcon(widgetId)
            val opacity = prefs.getOpacity(widgetId).coerceIn(10, 100)

            val views = RemoteViews(context.packageName, R.layout.widget_tasks_layout)

            // Appearance: light/dark background & explicit palette (safe across launcher processes)
            val bgRes = if (isNight) R.drawable.widget_background_dark else R.drawable.widget_background
            views.setImageViewResource(R.id.widget_bg_image, bgRes)
            views.setInt(R.id.widget_bg_image, "setImageAlpha", (opacity * 255) / 100)

            val titleColor = ContextCompat.getColor(
                context,
                if (isNight) R.color.widget_dark_title else R.color.widget_light_title
            )
            val subtitleColor = ContextCompat.getColor(
                context,
                if (isNight) R.color.widget_dark_subtitle else R.color.widget_light_subtitle
            )
            val iconTint = ContextCompat.getColor(
                context,
                if (isNight) R.color.widget_dark_icon_tint else R.color.widget_light_icon_tint
            )
            val dividerColor = ContextCompat.getColor(
                context,
                if (isNight) R.color.widget_dark_divider else R.color.widget_light_divider
            )
            val emptyColor = ContextCompat.getColor(
                context,
                if (isNight) R.color.widget_dark_empty else R.color.widget_light_empty
            )
            val footerColor = ContextCompat.getColor(
                context,
                if (isNight) R.color.widget_dark_footer else R.color.widget_light_footer
            )

            views.setTextColor(R.id.widget_title, titleColor)
            views.setTextColor(R.id.widget_subtitle, subtitleColor)
            views.setTextColor(R.id.widget_empty, emptyColor)
            views.setTextColor(R.id.widget_footer, footerColor)
            views.setInt(R.id.widget_divider, "setBackgroundColor", dividerColor)
            views.setInt(R.id.widget_filter_button, "setColorFilter", iconTint)
            views.setInt(R.id.widget_refresh_button, "setColorFilter", iconTint)
            views.setInt(R.id.widget_add_button, "setColorFilter", iconTint)

            views.setViewVisibility(R.id.widget_icon, if (showIcon) View.VISIBLE else View.GONE)

            // Subtitle reflects active filter
            val subtitleRes = when (filter) {
                WidgetPrefs.FILTER_TODAY -> R.string.widget_subtitle_today
                WidgetPrefs.FILTER_OVERDUE -> R.string.widget_subtitle_overdue
                else -> R.string.widget_subtitle_open
            }
            views.setTextViewText(R.id.widget_subtitle, context.getString(subtitleRes))

            // Bind ListView to RemoteViewsService with unique URI per widget
            val serviceIntent = Intent(context, TaskWidgetService::class.java).apply {
                putExtra(EXTRA_WIDGET_ID, widgetId)
                data = Uri.parse(toUri(Intent.URI_INTENT_SCHEME))
            }
            views.setRemoteAdapter(R.id.widget_list, serviceIntent)
            views.setEmptyView(R.id.widget_list, R.id.widget_empty)

            // Collection PendingIntent template MUST be FLAG_MUTABLE so fill-in extras survive
            val itemTemplateIntent = Intent(context, TaskWidgetTrampolineActivity::class.java).apply {
                putExtra(TaskWidgetActionsReceiver.EXTRA_WIDGET_ID, widgetId)
            }
            val itemTemplatePending = PendingIntent.getActivity(
                context,
                widgetId * 10 + 6,
                itemTemplateIntent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE
            )
            views.setPendingIntentTemplate(R.id.widget_list, itemTemplatePending)

            // Direct Activity PendingIntents for opening the app / creating a task
            views.setOnClickPendingIntent(
                R.id.widget_add_button,
                activityPendingIntent(context, widgetId * 10 + 1, "new_task", widgetId)
            )
            views.setOnClickPendingIntent(
                R.id.widget_icon,
                activityPendingIntent(context, widgetId * 10 + 4, "open_app", widgetId)
            )
            views.setOnClickPendingIntent(
                R.id.widget_footer,
                activityPendingIntent(context, widgetId * 10 + 5, "open_app", widgetId)
            )

            // Broadcast PendingIntents for in-place widget controls (refresh & cycle filter)
            val refreshIntent = Intent(context, TaskWidgetActionsReceiver::class.java).apply {
                action = ACTION_REFRESH
                putExtra(EXTRA_WIDGET_ID, widgetId)
            }
            views.setOnClickPendingIntent(
                R.id.widget_refresh_button,
                PendingIntent.getBroadcast(
                    context,
                    widgetId * 10 + 2,
                    refreshIntent,
                    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
                )
            )

            val filterIntent = Intent(context, TaskWidgetActionsReceiver::class.java).apply {
                action = "app.threestrands.mail.action.WIDGET_SWITCH_FILTER"
                putExtra(EXTRA_WIDGET_ID, widgetId)
            }
            views.setOnClickPendingIntent(
                R.id.widget_filter_button,
                PendingIntent.getBroadcast(
                    context,
                    widgetId * 10 + 3,
                    filterIntent,
                    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
                )
            )

            manager.updateAppWidget(widgetId, views)
        }
    }

    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == ACTION_REFRESH) {
            val id = intent.getIntExtra(EXTRA_WIDGET_ID, AppWidgetManager.INVALID_APPWIDGET_ID)
            if (id != AppWidgetManager.INVALID_APPWIDGET_ID) {
                refreshWidget(context, id)
            } else {
                refreshAll(context)
            }
            return
        }
        super.onReceive(context, intent)
    }

    override fun onEnabled(context: Context) {
        super.onEnabled(context)
        refreshAll(context)
    }

    override fun onUpdate(
        context: Context,
        appWidgetManager: AppWidgetManager,
        appWidgetIds: IntArray
    ) {
        for (id in appWidgetIds) {
            updateWidget(context, appWidgetManager, id)
            appWidgetManager.notifyAppWidgetViewDataChanged(id, R.id.widget_list)
        }
    }

    override fun onDeleted(context: Context, appWidgetIds: IntArray) {
        val prefs = WidgetPrefs.get(context)
        for (id in appWidgetIds) {
            prefs.clear(id)
        }
    }
}

class WidgetPrefs(private val context: Context) {
    companion object {
        const val FILTER_ALL = 0
        const val FILTER_TODAY = 1
        const val FILTER_OVERDUE = 2

        const val APPEARANCE_AUTO = 0
        const val APPEARANCE_LIGHT = 1
        const val APPEARANCE_DARK = 2

        private const val FILE = "threestrands_widget_prefs"

        fun get(context: Context): WidgetPrefs {
            return WidgetPrefs(context.applicationContext)
        }
    }

    private fun prefs(): SharedPreferences {
        return context.getSharedPreferences(FILE, Context.MODE_PRIVATE)
    }

    fun getFilter(widgetId: Int): Int = prefs().getInt("filter_$widgetId", FILTER_ALL)
    fun setFilter(widgetId: Int, filter: Int) = prefs().edit().putInt("filter_$widgetId", filter).commit()

    fun getAppearance(widgetId: Int): Int = prefs().getInt("appearance_$widgetId", APPEARANCE_AUTO)
    fun setAppearance(widgetId: Int, mode: Int) = prefs().edit().putInt("appearance_$widgetId", mode).commit()

    fun isNight(context: Context, widgetId: Int): Boolean {
        return when (getAppearance(widgetId)) {
            APPEARANCE_LIGHT -> false
            APPEARANCE_DARK -> true
            else -> (context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
                Configuration.UI_MODE_NIGHT_YES
        }
    }

    fun getShowIcon(widgetId: Int): Boolean = prefs().getBoolean("showIcon_$widgetId", true)
    fun setShowIcon(widgetId: Int, show: Boolean) = prefs().edit().putBoolean("showIcon_$widgetId", show).commit()

    fun getCompact(widgetId: Int): Boolean = prefs().getBoolean("compact_$widgetId", false)
    fun setCompact(widgetId: Int, compact: Boolean) = prefs().edit().putBoolean("compact_$widgetId", compact).commit()

    fun getShowCompleted(widgetId: Int): Boolean = prefs().getBoolean("showCompleted_$widgetId", false)
    fun setShowCompleted(widgetId: Int, show: Boolean) = prefs().edit().putBoolean("showCompleted_$widgetId", show).commit()

    fun getOpacity(widgetId: Int): Int = prefs().getInt("opacity_$widgetId", 100)
    fun setOpacity(widgetId: Int, opacity: Int) = prefs().edit().putInt("opacity_$widgetId", opacity.coerceIn(10, 100)).commit()

    fun getFontSmall(widgetId: Int): Boolean = prefs().getBoolean("fontSmall_$widgetId", false)
    fun setFontSmall(widgetId: Int, small: Boolean) = prefs().edit().putBoolean("fontSmall_$widgetId", small).commit()

    fun clear(widgetId: Int) {
        prefs().edit()
            .remove("filter_$widgetId")
            .remove("appearance_$widgetId")
            .remove("showIcon_$widgetId")
            .remove("compact_$widgetId")
            .remove("showCompleted_$widgetId")
            .remove("opacity_$widgetId")
            .remove("fontSmall_$widgetId")
            .commit()
    }
}
