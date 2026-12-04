package app.threestrands.mail

import android.content.Intent
import android.database.Cursor
import android.database.sqlite.SQLiteDatabase
import android.widget.RemoteViews
import android.widget.RemoteViewsService
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

class TaskWidgetService : RemoteViewsService() {

    override fun onGetViewFactory(intent: Intent): RemoteViewsFactory {
        val widgetId = intent.getIntExtra(
            TaskWidgetProvider.EXTRA_WIDGET_ID,
            android.appwidget.AppWidgetManager.INVALID_APPWIDGET_ID
        )
        return TaskWidgetDataProvider(this, intent, widgetId)
    }
}

data class WidgetTask(
    val id: String, // task id or note:<noteId>:<marker>
    val title: String,
    val context: String?,
    val dueText: String?,
    val dueKind: String?,
    val dueValue: String?,
    val status: String, // open/in_progress/completed
    val isNoteTask: Boolean,
    val noteId: String? = null,
    val markerId: String? = null,
    val completed: Boolean = false,
    val priority: Int = 0
)

class TaskWidgetDataProvider(
    private val context: android.content.Context,
    private val intent: Intent,
    private val appWidgetId: Int
) : RemoteViewsService.RemoteViewsFactory {

    private var tasks: List<WidgetTask> = emptyList()
    private var compact: Boolean = false
    private var fontSmall: Boolean = false

    override fun onCreate() {
        val prefs = WidgetPrefs.get(context)
        compact = if (appWidgetId != -1) prefs.getCompact(appWidgetId) else false
        fontSmall = if (appWidgetId != -1) prefs.getFontSmall(appWidgetId) else false
    }

    override fun onDataSetChanged() {
        loadTasks()
    }

    override fun onDestroy() {
        tasks = emptyList()
    }

    override fun getCount(): Int = tasks.size

    override fun getViewAt(position: Int): RemoteViews {
        val task = tasks[position]
        val views = RemoteViews(context.packageName, R.layout.widget_task_item)

        // Title
        views.setTextViewText(R.id.task_title, task.title)

        // Adjust font size for compact/small
        // RemoteViews doesn't support dynamic textSize via set? We can set via setTextViewTextSize if API available
        if (compact || fontSmall) {
            try {
                views.setTextViewTextSize(R.id.task_title, android.util.TypedValue.COMPLEX_UNIT_SP, 12f)
            } catch (_: Exception) {}
        }

        // Context (note title or subject)
        if (!task.context.isNullOrEmpty()) {
            views.setTextViewText(R.id.task_context, task.context)
            views.setViewVisibility(R.id.task_context, android.view.View.VISIBLE)
        } else {
            views.setViewVisibility(R.id.task_context, android.view.View.GONE)
        }

        // Due
        if (!task.dueText.isNullOrEmpty()) {
            views.setTextViewText(R.id.task_due, task.dueText)
            views.setViewVisibility(R.id.task_due, android.view.View.VISIBLE)
        } else {
            views.setViewVisibility(R.id.task_due, android.view.View.GONE)
        }

        // Priority bar visibility (Todoist compact feature)
        // For now show bar as small indicator for overdue tasks
        if (task.dueValue != null && isOverdue(task.dueValue)) {
            views.setViewVisibility(R.id.task_priority_bar, android.view.View.VISIBLE)
            // Color red for overdue
            views.setInt(R.id.task_priority_bar, "setBackgroundColor", 0xFFE57373.toInt())
        } else if (compact) {
            // In compact mode, we still show a thin bar for priority but no circle
            // Keep bar visible as subtle indicator
            views.setViewVisibility(R.id.task_priority_bar, android.view.View.GONE)
        } else {
            views.setViewVisibility(R.id.task_priority_bar, android.view.View.GONE)
        }

        // Checkbox visual: completed shows check, else empty circle
        // We use btn_check_button which toggles; for RemoteViews, set image based on completed
        // Using same drawable, but tint would indicate checked via check state is hard.
        // We set contentDescription accordingly.
        if (task.completed) {
            views.setImageViewResource(R.id.task_checkbox, android.R.drawable.btn_check_button) // checked
            // Add strikethrough not possible in RemoteViews easily; use italic
        } else {
            views.setImageViewResource(R.id.task_checkbox, android.R.drawable.btn_check_button)
        }

        // Note badge: show "Note" for note tasks
        if (task.isNoteTask) {
            views.setTextViewText(R.id.task_note_badge, "Note")
            views.setViewVisibility(R.id.task_note_badge, android.view.View.VISIBLE)
        } else {
            views.setViewVisibility(R.id.task_note_badge, android.view.View.GONE)
        }

        // Fill-in intent for tap-to-open (whole row)
        val fillIntent = Intent().apply {
            putExtra(TaskWidgetActionsReceiver.EXTRA_TASK_ID, task.id)
            if (task.noteId != null) putExtra(TaskWidgetActionsReceiver.EXTRA_NOTE_ID, task.noteId)
            if (task.markerId != null) putExtra(TaskWidgetActionsReceiver.EXTRA_MARKER_ID, task.markerId)
            putExtra(TaskWidgetActionsReceiver.EXTRA_IS_NOTE_TASK, task.isNoteTask)
            putExtra(TaskWidgetActionsReceiver.EXTRA_WIDGET_ID, appWidgetId)
        }
        views.setOnClickFillInIntent(R.id.task_content, fillIntent)

        // Also set fill for whole linear layout via content
        views.setOnClickFillInIntent(R.id.task_title, fillIntent)

        // Checkbox PendingIntent for toggle (direct for standalone)
        // Create a separate PendingIntent for checkbox that toggles without opening app for standalone
        // For now we route checkbox to same open-task flow; direct toggle via RECEIVER also available.
        // To allow direct complete, we set a PendingIntent on checkbox to toggle action
        val toggleIntent = Intent(context, TaskWidgetActionsReceiver::class.java).apply {
            action = "app.threestrands.mail.action.WIDGET_TOGGLE_TASK"
            putExtra(TaskWidgetActionsReceiver.EXTRA_TASK_ID, task.id)
            putExtra(TaskWidgetActionsReceiver.EXTRA_NOTE_ID, task.noteId)
            putExtra(TaskWidgetActionsReceiver.EXTRA_MARKER_ID, task.markerId)
            putExtra(TaskWidgetActionsReceiver.EXTRA_IS_NOTE_TASK, task.isNoteTask)
            putExtra(TaskWidgetActionsReceiver.EXTRA_WIDGET_ID, appWidgetId)
        }
        val togglePending = android.app.PendingIntent.getBroadcast(
            context,
            (task.id.hashCode() and 0xFFFFFF) + position,
            toggleIntent,
            android.app.PendingIntent.FLAG_UPDATE_CURRENT or
                if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.M)
                    android.app.PendingIntent.FLAG_IMMUTABLE else 0
        )
        views.setOnClickPendingIntent(R.id.task_checkbox, togglePending)

        return views
    }

    override fun getLoadingView(): RemoteViews? = null

    override fun getViewTypeCount(): Int = 1

    override fun getItemId(position: Int): Long = tasks[position].id.hashCode().toLong()

    override fun hasStableIds(): Boolean = true

    private fun loadTasks() {
        val prefs = WidgetPrefs.get(context)
        val filter = if (appWidgetId != -1) prefs.getFilter(appWidgetId) else WidgetPrefs.FILTER_ALL
        val showCompleted = if (appWidgetId != -1) prefs.getShowCompleted(appWidgetId) else false

        // First try to read widget snapshot JSON file if present (written by Rust app)
        // Otherwise fallback to SQLite direct.
        val snapshotTasks = loadFromSnapshot()
        if (snapshotTasks != null) {
            tasks = filterAndSort(snapshotTasks, filter, showCompleted)
            return
        }

        // Fallback to SQLite direct read
        val dbTasks = loadFromSQLite(filter, showCompleted)
        if (dbTasks != null) {
            tasks = dbTasks
            return
        }

        // If DB not available, show empty (widget will show empty view)
        tasks = emptyList()
    }

    private fun filterAndSort(list: List<WidgetTask>, filter: Int, showCompleted: Boolean): List<WidgetTask> {
        val filtered = list.filter { task ->
            if (showCompleted) true else !task.completed
        }.filter { task ->
            when (filter) {
                WidgetPrefs.FILTER_TODAY -> isDueToday(task.dueValue)
                WidgetPrefs.FILTER_OVERDUE -> task.dueValue != null && isOverdue(task.dueValue)
                else -> true // all open
            }
        }
        // Sort by dueValue ASC (nulls last), then title
        return filtered.sortedWith(compareBy(
            { it.dueValue == null },
            { it.dueValue ?: "" },
            { it.title.lowercase(Locale.ROOT) }
        ))
    }

    private fun loadFromSnapshot(): List<WidgetTask>? {
        // Placeholder: Rust could write widget_tasks.json in same dir as DB
        // Format: array of tasks with same fields as WidgetTask JSON
        // For now, try to read file; if not exists return null to fallback to SQLite
        return null
    }

    private fun loadFromSQLite(filter: Int, showCompleted: Boolean): List<WidgetTask>? {
        val dbFile = File(context.dataDir, "threestrands.sqlite")
        if (!dbFile.exists()) return null
        val walFile = File(context.dataDir, "threestrands.sqlite-wal")
        // On some devices, WAL may be large; we still open read-only

        var db: SQLiteDatabase? = null
        try {
            db = SQLiteDatabase.openDatabase(
                dbFile.absolutePath,
                null,
                SQLiteDatabase.OPEN_READONLY
            )
            // Set busy timeout for concurrent access with Rust writer
            db.rawQuery("PRAGMA busy_timeout = 5000", null).close()

            val result = mutableListOf<WidgetTask>()

            // Query standalone tasks
            try {
                val statusClause = if (showCompleted) "IN ('open','in_progress','completed')" else "IN ('open','in_progress')"
                val sql = """
                    SELECT id, title, subject_snapshot, status, due_kind, due_value
                    FROM tasks
                    WHERE status $statusClause
                    ORDER BY
                      CASE WHEN due_value IS NULL THEN 1 ELSE 0 END,
                      due_value ASC,
                      created_at DESC
                    LIMIT 100
                """.trimIndent()
                val cursor = db.rawQuery(sql, null)
                cursor.use {
                    while (it.moveToNext()) {
                        val id = it.getString(0) ?: continue
                        val title = it.getString(1) ?: ""
                        val subject = it.getString(2)
                        val status = it.getString(3) ?: "open"
                        val dueKind = it.getString(4)
                        val dueValue = it.getString(5)
                        val dueText = formatDue(dueKind, dueValue)
                        val completed = status == "completed"
                        // Apply filter later combined
                        if (!showCompleted && completed) continue
                        // Filter check
                        if (!passesFilter(filter, dueValue)) continue
                        result.add(
                            WidgetTask(
                                id = id,
                                title = title,
                                context = subject,
                                dueText = dueText,
                                dueKind = dueKind,
                                dueValue = dueValue,
                                status = status,
                                isNoteTask = false,
                                completed = completed
                            )
                        )
                    }
                }
            } catch (e: Exception) {
                // Table may not exist on fresh DB
            }

            // Query note tasks (round tasks)
            if (filter != WidgetPrefs.FILTER_TODAY || true) { // include always, filter applied below
                try {
                    // note_tasks has checked column; join notes for title and trashed check
                    val sql = """
                        SELECT t.marker_id, t.note_id, n.title, t.title, t.checked, n.updated_at
                        FROM note_tasks t
                        JOIN notes n ON n.id = t.note_id
                        WHERE n.trashed = 0
                        ORDER BY t.checked ASC, t.note_id, t.marker_id
                        LIMIT 100
                    """.trimIndent()
                    val cursor = db.rawQuery(sql, null)
                    cursor.use {
                        while (it.moveToNext()) {
                            val markerId = it.getString(0) ?: continue
                            val noteId = it.getString(1) ?: continue
                            val noteTitle = it.getString(2)
                            val title = it.getString(3) ?: ""
                            val checked = it.getInt(4) != 0
                            if (!showCompleted && checked) continue
                            // Note tasks have no due date; they pass FILTER_ALL and FILTER_OVERDUE rarely?
                            // For TODO: treat note tasks as not due today unless they have no date => only show in ALL
                            // For today/overdue filters, exclude note tasks (no due)
                            if (filter == WidgetPrefs.FILTER_TODAY || filter == WidgetPrefs.FILTER_OVERDUE) {
                                // Note tasks don't have due; skip for those filters
                                continue
                            }
                            val synId = "note:$noteId:$markerId"
                            result.add(
                                WidgetTask(
                                    id = synId,
                                    title = title,
                                    context = noteTitle,
                                    dueText = null,
                                    dueKind = null,
                                    dueValue = null,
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
                    // note_tasks table may not exist yet
                }
            }

            // Sort combined: due date first (nulls last), then title
            val sorted = result.sortedWith(compareBy(
                { it.dueValue == null },
                { it.dueValue ?: "" },
                { it.title.lowercase(Locale.ROOT) }
            )).take(50) // Limit for widget performance

            return sorted
        } catch (e: Exception) {
            return null
        } finally {
            try { db?.close() } catch (_: Exception) {}
        }
    }

    private fun passesFilter(filter: Int, dueValue: String?): Boolean {
        return when (filter) {
            WidgetPrefs.FILTER_ALL -> true
            WidgetPrefs.FILTER_TODAY -> dueValue != null && isDueToday(dueValue)
            WidgetPrefs.FILTER_OVERDUE -> dueValue != null && isOverdue(dueValue)
            else -> true
        }
    }

    private fun formatDue(kind: String?, value: String?): String? {
        if (value.isNullOrEmpty()) return null
        return try {
            // dueValue is ISO date "YYYY-MM-DD" or datetime
            // Use SimpleDateFormat to render nicely? Keep raw for v1 but attempt localized short.
            val inputFmt = if (value.contains("T")) {
                SimpleDateFormat("yyyy-MM-dd'T'HH:mm:ss", Locale.US)
            } else {
                SimpleDateFormat("yyyy-MM-dd", Locale.US)
            }
            val date = inputFmt.parse(value) ?: return null
            val now = Date()
            val todaySdf = SimpleDateFormat("yyyy-MM-dd", Locale.US)
            val today = todaySdf.format(now)
            val dueDay = todaySdf.format(date)
            when {
                dueDay == today -> "Today"
                dueDay == todaySdf.format(Date(now.time - 86400000)) -> "Yesterday"
                value.contains("T") -> SimpleDateFormat("MMM d, h:mm a", Locale.getDefault()).format(date)
                else -> SimpleDateFormat("MMM d", Locale.getDefault()).format(date)
            }
        } catch (e: Exception) {
            value
        }
    }

    private fun isDueToday(dueValue: String?): Boolean {
        if (dueValue.isNullOrEmpty()) return false
        return try {
            val day = dueValue.substring(0, 10)
            val today = SimpleDateFormat("yyyy-MM-dd", Locale.US).format(Date())
            day == today
        } catch (_: Exception) {
            false
        }
    }

    private fun isOverdue(dueValue: String?): Boolean {
        if (dueValue.isNullOrEmpty()) return false
        return try {
            val day = dueValue.substring(0, 10)
            val today = SimpleDateFormat("yyyy-MM-dd", Locale.US).format(Date())
            day < today
        } catch (_: Exception) {
            false
        }
    }
}
