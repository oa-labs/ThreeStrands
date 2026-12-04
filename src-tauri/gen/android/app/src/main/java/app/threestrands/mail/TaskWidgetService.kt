package app.threestrands.mail

import android.appwidget.AppWidgetManager
import android.content.Context
import android.content.Intent
import android.database.sqlite.SQLiteDatabase
import android.text.SpannableString
import android.text.Spanned
import android.text.style.StrikethroughSpan
import android.util.Log
import android.util.TypedValue
import android.view.View
import android.widget.RemoteViews
import android.widget.RemoteViewsService
import androidx.core.content.ContextCompat
import java.io.File
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.OffsetDateTime
import java.time.ZoneId
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter
import java.util.Locale

class TaskWidgetService : RemoteViewsService() {

    override fun onGetViewFactory(intent: Intent): RemoteViewsFactory {
        val widgetId = intent.getIntExtra(
            TaskWidgetProvider.EXTRA_WIDGET_ID,
            AppWidgetManager.INVALID_APPWIDGET_ID
        )
        return TaskWidgetDataProvider(this, widgetId)
    }
}

data class WidgetTask(
    val id: String, // task id or note:<noteId>:<marker>
    val title: String,
    val context: String?,
    val dueText: String?,
    val dueDate: LocalDate?,
    val sortKey: String,
    val status: String, // open/in_progress/completed
    val isNoteTask: Boolean,
    val noteId: String? = null,
    val markerId: String? = null,
    val completed: Boolean = false
)

class TaskWidgetDataProvider(
    private val context: Context,
    private val appWidgetId: Int
) : RemoteViewsService.RemoteViewsFactory {

    companion object {
        private const val TAG = "TaskWidget"
    }

    private var tasks: List<WidgetTask> = emptyList()
    private var compact: Boolean = false
    private var fontSmall: Boolean = false
    private var isNight: Boolean = false

    override fun onCreate() {
        readPrefs()
    }

    override fun onDataSetChanged() {
        readPrefs()
        loadTasks()
    }

    override fun onDestroy() {
        tasks = emptyList()
    }

    override fun getCount(): Int = tasks.size

    override fun getViewAt(position: Int): RemoteViews {
        val task = tasks[position]
        val layoutRes = if (compact) R.layout.widget_task_item_compact else R.layout.widget_task_item
        val views = RemoteViews(context.packageName, layoutRes)

        val titleColor = ContextCompat.getColor(
            context,
            when {
                task.completed -> if (isNight) R.color.widget_dark_completed else R.color.widget_light_completed
                isNight -> R.color.widget_dark_task_title
                else -> R.color.widget_light_task_title
            }
        )
        val contextColor = ContextCompat.getColor(
            context,
            if (isNight) R.color.widget_dark_task_context else R.color.widget_light_task_context
        )
        val dueColor = ContextCompat.getColor(
            context,
            if (isNight) R.color.widget_dark_task_due else R.color.widget_light_task_due
        )
        val checkboxColor = ContextCompat.getColor(
            context,
            when {
                task.completed -> if (isNight) R.color.widget_dark_completed else R.color.widget_light_completed
                isNight -> R.color.widget_dark_checkbox
                else -> R.color.widget_light_checkbox
            }
        )
        val badgeTextColor = ContextCompat.getColor(
            context,
            if (isNight) R.color.widget_dark_badge_text else R.color.widget_light_badge_text
        )

        // Title with strikethrough for completed tasks
        val titleText: CharSequence = if (task.completed) {
            SpannableString(task.title).apply {
                setSpan(StrikethroughSpan(), 0, length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            }
        } else {
            task.title
        }
        views.setTextViewText(R.id.task_title, titleText)
        views.setTextColor(R.id.task_title, titleColor)

        val titleSp = when {
            fontSmall && compact -> 11.5f
            fontSmall -> 12f
            compact -> 13f
            else -> 14f
        }
        val contextSp = when {
            fontSmall -> 10.5f
            compact -> 11f
            else -> 12f
        }
        val dueSp = if (fontSmall || compact) 10f else 11f
        views.setTextViewTextSize(R.id.task_title, TypedValue.COMPLEX_UNIT_SP, titleSp)
        views.setTextViewTextSize(R.id.task_context, TypedValue.COMPLEX_UNIT_SP, contextSp)
        views.setTextViewTextSize(R.id.task_due, TypedValue.COMPLEX_UNIT_SP, dueSp)

        // Context (note title or email subject)
        if (!task.context.isNullOrEmpty()) {
            views.setTextViewText(R.id.task_context, task.context)
            views.setTextColor(R.id.task_context, contextColor)
            views.setViewVisibility(R.id.task_context, View.VISIBLE)
        } else {
            views.setViewVisibility(R.id.task_context, View.GONE)
        }

        // Due date
        if (!task.dueText.isNullOrEmpty()) {
            views.setTextViewText(R.id.task_due, task.dueText)
            views.setTextColor(R.id.task_due, dueColor)
            views.setViewVisibility(R.id.task_due, View.VISIBLE)
        } else {
            views.setViewVisibility(R.id.task_due, View.GONE)
        }

        // Left bar: red for overdue open tasks, subtle accent for in_progress tasks
        val today = LocalDate.now()
        when {
            !task.completed && task.dueDate != null && task.dueDate.isBefore(today) -> {
                views.setViewVisibility(R.id.task_priority_bar, View.VISIBLE)
                views.setInt(R.id.task_priority_bar, "setBackgroundColor", 0xFFE57373.toInt())
            }
            !task.completed && task.status == "in_progress" -> {
                views.setViewVisibility(R.id.task_priority_bar, View.VISIBLE)
                views.setInt(R.id.task_priority_bar, "setBackgroundColor", checkboxColor)
            }
            else -> {
                views.setViewVisibility(R.id.task_priority_bar, View.GONE)
            }
        }

        // Checkbox visual: distinct open vs completed vector drawables
        views.setImageViewResource(
            R.id.task_checkbox,
            if (task.completed) R.drawable.ic_widget_check_circle else R.drawable.ic_widget_circle
        )
        views.setInt(R.id.task_checkbox, "setColorFilter", checkboxColor)

        // Note badge
        if (task.isNoteTask) {
            views.setTextViewText(R.id.task_note_badge, "Note")
            views.setTextColor(R.id.task_note_badge, badgeTextColor)
            views.setViewVisibility(R.id.task_note_badge, View.VISIBLE)
        } else {
            views.setViewVisibility(R.id.task_note_badge, View.GONE)
        }

        // Collection items MUST use setOnClickFillInIntent with the PendingIntent template
        val openFillIntent = Intent().apply {
            putExtra(TaskWidgetTrampolineActivity.EXTRA_ITEM_ACTION, TaskWidgetTrampolineActivity.ACTION_OPEN)
            putExtra(TaskWidgetActionsReceiver.EXTRA_TASK_ID, task.id)
            if (task.noteId != null) putExtra(TaskWidgetActionsReceiver.EXTRA_NOTE_ID, task.noteId)
            if (task.markerId != null) putExtra(TaskWidgetActionsReceiver.EXTRA_MARKER_ID, task.markerId)
            putExtra(TaskWidgetActionsReceiver.EXTRA_IS_NOTE_TASK, task.isNoteTask)
            putExtra(TaskWidgetActionsReceiver.EXTRA_WIDGET_ID, appWidgetId)
        }
        views.setOnClickFillInIntent(R.id.task_content, openFillIntent)

        val toggleFillIntent = Intent().apply {
            putExtra(
                TaskWidgetTrampolineActivity.EXTRA_ITEM_ACTION,
                if (task.completed || task.isNoteTask) {
                    TaskWidgetTrampolineActivity.ACTION_OPEN
                } else {
                    TaskWidgetTrampolineActivity.ACTION_TOGGLE
                }
            )
            putExtra(TaskWidgetActionsReceiver.EXTRA_TASK_ID, task.id)
            if (task.noteId != null) putExtra(TaskWidgetActionsReceiver.EXTRA_NOTE_ID, task.noteId)
            if (task.markerId != null) putExtra(TaskWidgetActionsReceiver.EXTRA_MARKER_ID, task.markerId)
            putExtra(TaskWidgetActionsReceiver.EXTRA_IS_NOTE_TASK, task.isNoteTask)
            putExtra(TaskWidgetActionsReceiver.EXTRA_WIDGET_ID, appWidgetId)
        }
        views.setOnClickFillInIntent(R.id.task_checkbox, toggleFillIntent)

        return views
    }

    override fun getLoadingView(): RemoteViews? = null

    override fun getViewTypeCount(): Int = 2

    override fun getItemId(position: Int): Long = tasks[position].id.hashCode().toLong()

    override fun hasStableIds(): Boolean = true

    private fun readPrefs() {
        val prefs = WidgetPrefs.get(context)
        if (appWidgetId != AppWidgetManager.INVALID_APPWIDGET_ID) {
            compact = prefs.getCompact(appWidgetId)
            fontSmall = prefs.getFontSmall(appWidgetId)
            isNight = prefs.isNight(context, appWidgetId)
        } else {
            compact = false
            fontSmall = false
            isNight = false
        }
    }

    private fun loadTasks() {
        val prefs = WidgetPrefs.get(context)
        val filter = if (appWidgetId != AppWidgetManager.INVALID_APPWIDGET_ID) {
            prefs.getFilter(appWidgetId)
        } else {
            WidgetPrefs.FILTER_ALL
        }
        val showCompleted = if (appWidgetId != AppWidgetManager.INVALID_APPWIDGET_ID) {
            prefs.getShowCompleted(appWidgetId)
        } else {
            false
        }

        tasks = loadFromSQLite(filter, showCompleted) ?: emptyList()
    }

    private fun loadFromSQLite(filter: Int, showCompleted: Boolean): List<WidgetTask>? {
        val dbFile = File(context.dataDir, "threestrands.sqlite")
        if (!dbFile.exists()) return null

        var db: SQLiteDatabase? = null
        return try {
            db = SQLiteDatabase.openDatabase(
                dbFile.absolutePath,
                null,
                SQLiteDatabase.OPEN_READONLY
            )
            db.rawQuery("PRAGMA busy_timeout = 5000", null).close()

            val result = mutableListOf<WidgetTask>()
            val today = LocalDate.now()

            // Query standalone tasks
            try {
                val statusClause = if (showCompleted) {
                    "IN ('open','in_progress','completed')"
                } else {
                    "IN ('open','in_progress')"
                }
                val sql = """
                    SELECT id, title, subject_snapshot, status, due_kind, due_value
                    FROM tasks
                    WHERE status $statusClause
                    ORDER BY
                      CASE WHEN status = 'completed' THEN 1 ELSE 0 END,
                      CASE WHEN due_value IS NULL THEN 1 ELSE 0 END,
                      due_value ASC,
                      created_at DESC
                    LIMIT 100
                """.trimIndent()
                db.rawQuery(sql, null).use { cursor ->
                    while (cursor.moveToNext()) {
                        val id = cursor.getString(0) ?: continue
                        val title = cursor.getString(1) ?: ""
                        val subject = cursor.getString(2)
                        val status = cursor.getString(3) ?: "open"
                        val dueKind = cursor.getString(4)
                        val dueValue = cursor.getString(5)
                        val completed = status == "completed"
                        if (!showCompleted && completed) continue

                        val parsedDue = parseDue(dueKind, dueValue)
                        val dueDate = parsedDue?.first
                        if (!passesFilter(filter, dueDate, today)) continue

                        result.add(
                            WidgetTask(
                                id = id,
                                title = title,
                                context = subject,
                                dueText = formatDue(parsedDue, today, dueValue),
                                dueDate = dueDate,
                                sortKey = dueDate?.toString() ?: "",
                                status = status,
                                isNoteTask = false,
                                completed = completed
                            )
                        )
                    }
                }
            } catch (e: Exception) {
                Log.w(TAG, "Failed querying standalone tasks", e)
            }

            // Query note tasks (only in All view since note tasks do not carry due dates)
            if (filter == WidgetPrefs.FILTER_ALL) {
                try {
                    val sql = """
                        SELECT t.marker_id, t.note_id, n.title, t.title, t.checked
                        FROM note_tasks t
                        JOIN notes n ON n.id = t.note_id
                        WHERE n.trashed = 0
                        ORDER BY t.checked ASC, t.note_id, t.marker_id
                        LIMIT 100
                    """.trimIndent()
                    db.rawQuery(sql, null).use { cursor ->
                        while (cursor.moveToNext()) {
                            val markerId = cursor.getString(0) ?: continue
                            val noteId = cursor.getString(1) ?: continue
                            val noteTitle = cursor.getString(2)
                            val title = cursor.getString(3) ?: ""
                            val checked = cursor.getInt(4) != 0
                            if (!showCompleted && checked) continue

                            result.add(
                                WidgetTask(
                                    id = "note:$noteId:$markerId",
                                    title = title,
                                    context = noteTitle,
                                    dueText = null,
                                    dueDate = null,
                                    sortKey = "",
                                    status = if (checked) "completed" else "open",
                                    isNoteTask = true,
                                    noteId = noteId,
                                    markerId = markerId,
                                    completed = checked
                                )
                            )
                        }
                    }
                } catch (e: Exception) {
                    Log.w(TAG, "Failed querying note tasks", e)
                }
            }

            result.sortedWith(
                compareBy(
                    { it.completed },
                    { it.dueDate == null },
                    { it.sortKey },
                    { it.title.lowercase(Locale.ROOT) }
                )
            ).take(50)
        } catch (e: Exception) {
            Log.w(TAG, "Failed loading widget tasks from SQLite", e)
            null
        } finally {
            try {
                db?.close()
            } catch (_: Exception) {
            }
        }
    }

    private fun passesFilter(filter: Int, dueDate: LocalDate?, today: LocalDate): Boolean {
        return when (filter) {
            WidgetPrefs.FILTER_TODAY -> dueDate != null && dueDate == today
            WidgetPrefs.FILTER_OVERDUE -> dueDate != null && dueDate.isBefore(today)
            else -> true
        }
    }

    private fun parseDue(dueKind: String?, value: String?): Pair<LocalDate, ZonedDateTime?>? {
        if (value.isNullOrBlank() || dueKind == "none") return null
        val zone = ZoneId.systemDefault()
        if (dueKind == "datetime" || value.contains('T')) {
            try {
                val zdt = OffsetDateTime.parse(value).atZoneSameInstant(zone)
                return zdt.toLocalDate() to zdt
            } catch (_: Exception) {
            }
            try {
                val zdt = LocalDateTime.parse(value).atZone(zone)
                return zdt.toLocalDate() to zdt
            } catch (_: Exception) {
            }
        }
        return try {
            LocalDate.parse(value.take(10)) to null
        } catch (e: Exception) {
            Log.w(TAG, "Could not parse due date '$value'", e)
            null
        }
    }

    private fun formatDue(
        parsed: Pair<LocalDate, ZonedDateTime?>?,
        today: LocalDate,
        rawValue: String?
    ): String? {
        if (parsed == null) return rawValue?.takeIf { it.isNotBlank() }
        val (dueDate, zonedDateTime) = parsed
        val locale = Locale.getDefault()
        return when (dueDate) {
            today -> if (zonedDateTime != null) {
                "Today, ${zonedDateTime.format(DateTimeFormatter.ofPattern("h:mm a", locale))}"
            } else {
                "Today"
            }
            today.minusDays(1) -> "Yesterday"
            today.plusDays(1) -> "Tomorrow"
            else -> if (zonedDateTime != null) {
                zonedDateTime.format(DateTimeFormatter.ofPattern("MMM d, h:mm a", locale))
            } else {
                dueDate.format(DateTimeFormatter.ofPattern("MMM d", locale))
            }
        }
    }
}
