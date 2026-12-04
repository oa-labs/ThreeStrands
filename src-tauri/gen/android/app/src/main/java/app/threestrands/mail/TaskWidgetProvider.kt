package app.threestrands.mail

import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.net.Uri
import android.widget.RemoteViews
import android.os.Build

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
            }
            // Notify data set changed for ListView
            for (id in ids) {
                val intent = Intent(context, TaskWidgetService::class.java).apply {
                    putExtra(EXTRA_WIDGET_ID, id)
                    data = Uri.parse(toString() + id)
                }
                manager.notifyAppWidgetViewDataChanged(id, R.id.widget_list)
            }
        }

        @JvmStatic
        fun refreshWidget(context: Context, widgetId: Int) {
            val manager = AppWidgetManager.getInstance(context)
            updateWidget(context, manager, widgetId)
            manager.notifyAppWidgetViewDataChanged(widgetId, R.id.widget_list)
        }

        private fun updateWidget(
            context: Context,
            manager: AppWidgetManager,
            widgetId: Int
        ) {
            val prefs = WidgetPrefs.get(context)
            val filter = prefs.getFilter(widgetId)
            val themeMode = prefs.getAppearance(widgetId) // 0 auto, 1 light, 2 dark
            val showIcon = prefs.getShowIcon(widgetId)
            val compact = prefs.getCompact(widgetId)
            val showCompleted = prefs.getShowCompleted(widgetId)
            val opacity = prefs.getOpacity(widgetId)
            val fontSmall = prefs.getFontSmall(widgetId)

            // Determine night mode
            val isNight: Boolean = when (themeMode) {
                1 -> false
                2 -> true
                else -> (context.resources.configuration.uiMode and android.content.res.Configuration.UI_MODE_NIGHT_MASK) ==
                        android.content.res.Configuration.UI_MODE_NIGHT_YES
            }

            // Choose layout with theme
            // We set same layout but apply opacity and theme via RemoteViews
            val views = RemoteViews(context.packageName, R.layout.widget_tasks_layout)

            // Background: light vs dark
            val bgRes = if (isNight) R.drawable.widget_background_dark else R.drawable.widget_background
            views.setViewVisibility(R.id.widget_icon, if (showIcon) android.view.View.VISIBLE else android.view.View.GONE)

            // Subtitle reflects filter
            val subtitleRes = when (filter) {
                WidgetPrefs.FILTER_TODAY -> R.string.widget_subtitle_today
                WidgetPrefs.FILTER_OVERDUE -> R.string.widget_subtitle_overdue
                else -> R.string.widget_subtitle_open
            }
            views.setTextViewText(R.id.widget_subtitle, context.getString(subtitleRes))

            // Opacity: set alpha on root
            // RemoteViews alpha not directly, we simulate by setting background alpha via image? For MVP, store and apply to a wrapper view if needed.
            // We apply to the list and header using setInt on background?
            // Simple: setAlpha via reflection not available; we ignore for v1 except persisting.

            // Set up ListView with RemoteViewsService
            val serviceIntent = Intent(context, TaskWidgetService::class.java).apply {
                putExtra(EXTRA_WIDGET_ID, widgetId)
                // Unique URI per widget so data updates are per-widget
                data = Uri.parse(toString() + widgetId)
            }
            views.setRemoteAdapter(R.id.widget_list, serviceIntent)

            // PendingIntent templates for list items
            // Item click (open task)
            val openTaskIntent = Intent(
                context,
                TaskWidgetActionsReceiver::class.java
            ).apply {
                action = "app.threestrands.mail.action.WIDGET_OPEN_TASK"
                putExtra(EXTRA_WIDGET_ID, widgetId)
            }
            val openPending = android.app.PendingIntent.getBroadcast(
                context,
                0,
                openTaskIntent,
                android.app.PendingIntent.FLAG_UPDATE_CURRENT or
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) android.app.PendingIntent.FLAG_IMMUTABLE else 0
            )
            views.setPendingIntentTemplate(R.id.widget_list, openPending)
            views.setEmptyView(R.id.widget_list, R.id.widget_empty)

            // Header buttons PendingIntents
            // Add task
            val addIntent = Intent(context, TaskWidgetActionsReceiver::class.java).apply {
                action = "app.threestrands.mail.action.WIDGET_ADD_TASK"
                putExtra(EXTRA_WIDGET_ID, widgetId)
            }
            views.setOnClickPendingIntent(
                R.id.widget_add_button,
                android.app.PendingIntent.getBroadcast(
                    context,
                    widgetId * 10 + 1,
                    addIntent,
                    android.app.PendingIntent.FLAG_UPDATE_CURRENT or
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) android.app.PendingIntent.FLAG_IMMUTABLE else 0
                )
            )

            // Refresh
            val refreshIntent = Intent(context, TaskWidgetActionsReceiver::class.java).apply {
                action = ACTION_REFRESH
                putExtra(EXTRA_WIDGET_ID, widgetId)
            }
            views.setOnClickPendingIntent(
                R.id.widget_refresh_button,
                android.app.PendingIntent.getBroadcast(
                    context,
                    widgetId * 10 + 2,
                    refreshIntent,
                    android.app.PendingIntent.FLAG_UPDATE_CURRENT or
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) android.app.PendingIntent.FLAG_IMMUTABLE else 0
                )
            )

            // Filter switch
            val filterIntent = Intent(context, TaskWidgetActionsReceiver::class.java).apply {
                action = "app.threestrands.mail.action.WIDGET_SWITCH_FILTER"
                putExtra(EXTRA_WIDGET_ID, widgetId)
            }
            views.setOnClickPendingIntent(
                R.id.widget_filter_button,
                android.app.PendingIntent.getBroadcast(
                    context,
                    widgetId * 10 + 3,
                    filterIntent,
                    android.app.PendingIntent.FLAG_UPDATE_CURRENT or
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) android.app.PendingIntent.FLAG_IMMUTABLE else 0
                )
            )

            // Open app (icon and footer)
            val openAppIntent = Intent(context, TaskWidgetActionsReceiver::class.java).apply {
                action = "app.threestrands.mail.action.WIDGET_OPEN_APP"
                putExtra(EXTRA_WIDGET_ID, widgetId)
            }
            views.setOnClickPendingIntent(
                R.id.widget_icon,
                android.app.PendingIntent.getBroadcast(
                    context,
                    widgetId * 10 + 4,
                    openAppIntent,
                    android.app.PendingIntent.FLAG_UPDATE_CURRENT or
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) android.app.PendingIntent.FLAG_IMMUTABLE else 0
                )
            )
            views.setOnClickPendingIntent(
                R.id.widget_footer,
                android.app.PendingIntent.getBroadcast(
                    context,
                    widgetId * 10 + 5,
                    openAppIntent,
                    android.app.PendingIntent.FLAG_UPDATE_CURRENT or
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) android.app.PendingIntent.FLAG_IMMUTABLE else 0
                )
            )

            // Apply compact mode and font size hints via extra in service intent
            // Service reads prefs directly, so no need to pass, but we store for clarity.

            manager.updateAppWidget(widgetId, views)
        }
    }

    override fun onReceive(context: Context, intent: Intent) {
        // Handle internal refresh broadcast from Rust/plugin
        if (intent.action == ACTION_REFRESH) {
            val id = intent.getIntExtra(EXTRA_WIDGET_ID, android.appwidget.AppWidgetManager.INVALID_APPWIDGET_ID)
            if (id != android.appwidget.AppWidgetManager.INVALID_APPWIDGET_ID) {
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
        // Trigger initial refresh
        refreshAll(context)
    }

    override fun onUpdate(
        context: Context,
        appWidgetManager: AppWidgetManager,
        appWidgetIds: IntArray
    ) {
        for (id in appWidgetIds) {
            updateWidget(context, appWidgetManager, id)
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

    fun getAppearance(widgetId: Int): Int = prefs().getInt("appearance_$widgetId", 0)
    fun setAppearance(widgetId: Int, mode: Int) = prefs().edit().putInt("appearance_$widgetId", mode).commit()

    fun getShowIcon(widgetId: Int): Boolean = prefs().getBoolean("showIcon_$widgetId", true)
    fun setShowIcon(widgetId: Int, show: Boolean) = prefs().edit().putBoolean("showIcon_$widgetId", show).commit()

    fun getCompact(widgetId: Int): Boolean = prefs().getBoolean("compact_$widgetId", false)
    fun setCompact(widgetId: Int, compact: Boolean) = prefs().edit().putBoolean("compact_$widgetId", compact).commit()

    fun getShowCompleted(widgetId: Int): Boolean = prefs().getBoolean("showCompleted_$widgetId", false)
    fun setShowCompleted(widgetId: Int, show: Boolean) = prefs().edit().putBoolean("showCompleted_$widgetId", show).commit()

    fun getOpacity(widgetId: Int): Int = prefs().getInt("opacity_$widgetId", 100)
    fun setOpacity(widgetId: Int, opacity: Int) = prefs().edit().putInt("opacity_$widgetId", opacity).commit()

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
