package app.threestrands.mail

import android.appwidget.AppWidgetManager
import android.content.Intent
import android.content.res.Configuration
import android.os.Bundle
import android.util.TypedValue
import android.view.View
import android.widget.AdapterView
import android.widget.ArrayAdapter
import android.widget.Button
import android.widget.CheckBox
import android.widget.ImageView
import android.widget.RadioGroup
import android.widget.SeekBar
import android.widget.Spinner
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat

class TaskWidgetConfigActivity : AppCompatActivity() {

    private var appWidgetId: Int = AppWidgetManager.INVALID_APPWIDGET_ID
    private lateinit var prefs: WidgetPrefs

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setResult(RESULT_CANCELED)

        appWidgetId = intent.getIntExtra(
            AppWidgetManager.EXTRA_APPWIDGET_ID,
            AppWidgetManager.INVALID_APPWIDGET_ID
        )
        if (appWidgetId == AppWidgetManager.INVALID_APPWIDGET_ID) {
            finish()
            return
        }

        setContentView(R.layout.widget_tasks_config_layout)
        prefs = WidgetPrefs.get(this)

        val previewBg = findViewById<ImageView>(R.id.config_preview_bg)
        val previewIcon = findViewById<ImageView>(R.id.config_preview_icon)
        val previewTitle = findViewById<TextView>(R.id.config_preview_title)
        val previewAdd = findViewById<TextView>(R.id.config_preview_add)
        val previewDivider = findViewById<View>(R.id.config_preview_divider)
        val previewSample = findViewById<TextView>(R.id.config_preview_sample)

        val spinner = findViewById<Spinner>(R.id.config_appearance_spinner)
        val appearanceOptions = arrayOf(
            getString(R.string.widget_appearance_auto),
            getString(R.string.widget_appearance_light),
            getString(R.string.widget_appearance_dark)
        )
        val adapter = ArrayAdapter(this, android.R.layout.simple_spinner_item, appearanceOptions)
        adapter.setDropDownViewResource(android.R.layout.simple_spinner_dropdown_item)
        spinner.adapter = adapter
        spinner.setSelection(prefs.getAppearance(appWidgetId))

        val filterGroup = findViewById<RadioGroup>(R.id.config_filter_group)
        when (prefs.getFilter(appWidgetId)) {
            WidgetPrefs.FILTER_TODAY -> filterGroup.check(R.id.config_filter_today)
            WidgetPrefs.FILTER_OVERDUE -> filterGroup.check(R.id.config_filter_overdue)
            else -> filterGroup.check(R.id.config_filter_all)
        }

        val showIcon = findViewById<CheckBox>(R.id.config_show_icon)
        showIcon.isChecked = prefs.getShowIcon(appWidgetId)

        val compact = findViewById<CheckBox>(R.id.config_compact)
        compact.isChecked = prefs.getCompact(appWidgetId)

        val showCompleted = findViewById<CheckBox>(R.id.config_show_completed)
        showCompleted.isChecked = prefs.getShowCompleted(appWidgetId)

        val opacityBar = findViewById<SeekBar>(R.id.config_opacity)
        val opacityVal = findViewById<TextView>(R.id.config_opacity_value)
        val currentOpacity = prefs.getOpacity(appWidgetId).coerceIn(10, 100)
        opacityBar.min = 10
        opacityBar.max = 100
        opacityBar.progress = currentOpacity
        opacityVal.text = "$currentOpacity%"

        val fontGroup = findViewById<RadioGroup>(R.id.config_font_group)
        if (prefs.getFontSmall(appWidgetId)) {
            fontGroup.check(R.id.config_font_small)
        } else {
            fontGroup.check(R.id.config_font_normal)
        }

        fun updatePreview() {
            val isNight = when (spinner.selectedItemPosition) {
                WidgetPrefs.APPEARANCE_LIGHT -> false
                WidgetPrefs.APPEARANCE_DARK -> true
                else -> (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
                    Configuration.UI_MODE_NIGHT_YES
            }
            previewBg.setImageResource(
                if (isNight) R.drawable.widget_background_dark else R.drawable.widget_background
            )
            previewBg.imageAlpha = (opacityBar.progress.coerceIn(10, 100) * 255) / 100
            previewTitle.setTextColor(
                ContextCompat.getColor(
                    this,
                    if (isNight) R.color.widget_dark_title else R.color.widget_light_title
                )
            )
            previewAdd.setTextColor(
                ContextCompat.getColor(
                    this,
                    if (isNight) R.color.widget_dark_icon_tint else R.color.widget_light_icon_tint
                )
            )
            previewDivider.setBackgroundColor(
                ContextCompat.getColor(
                    this,
                    if (isNight) R.color.widget_dark_divider else R.color.widget_light_divider
                )
            )
            previewSample.setTextColor(
                ContextCompat.getColor(
                    this,
                    if (isNight) R.color.widget_dark_task_context else R.color.widget_light_task_context
                )
            )
            previewIcon.visibility = if (showIcon.isChecked) View.VISIBLE else View.GONE
            val small = fontGroup.checkedRadioButtonId == R.id.config_font_small
            previewSample.setTextSize(TypedValue.COMPLEX_UNIT_SP, if (small) 12f else 14f)
        }

        updatePreview()

        spinner.onItemSelectedListener = object : AdapterView.OnItemSelectedListener {
            override fun onItemSelected(parent: AdapterView<*>?, view: View?, pos: Int, id: Long) {
                updatePreview()
            }
            override fun onNothingSelected(parent: AdapterView<*>?) {}
        }
        showIcon.setOnCheckedChangeListener { _, _ -> updatePreview() }
        fontGroup.setOnCheckedChangeListener { _, _ -> updatePreview() }
        opacityBar.setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
            override fun onProgressChanged(seekBar: SeekBar, progress: Int, fromUser: Boolean) {
                val clamped = progress.coerceIn(10, 100)
                opacityVal.text = "$clamped%"
                updatePreview()
            }
            override fun onStartTrackingTouch(seekBar: SeekBar?) {}
            override fun onStopTrackingTouch(seekBar: SeekBar?) {}
        })

        findViewById<Button>(R.id.config_cancel).setOnClickListener { finish() }

        findViewById<Button>(R.id.config_save).setOnClickListener {
            prefs.setAppearance(appWidgetId, spinner.selectedItemPosition)

            val filterSelection = when (filterGroup.checkedRadioButtonId) {
                R.id.config_filter_today -> WidgetPrefs.FILTER_TODAY
                R.id.config_filter_overdue -> WidgetPrefs.FILTER_OVERDUE
                else -> WidgetPrefs.FILTER_ALL
            }
            prefs.setFilter(appWidgetId, filterSelection)

            prefs.setShowIcon(appWidgetId, showIcon.isChecked)
            prefs.setCompact(appWidgetId, compact.isChecked)
            prefs.setShowCompleted(appWidgetId, showCompleted.isChecked)
            prefs.setOpacity(appWidgetId, opacityBar.progress.coerceIn(10, 100))
            prefs.setFontSmall(appWidgetId, fontGroup.checkedRadioButtonId == R.id.config_font_small)

            TaskWidgetProvider.refreshWidget(this, appWidgetId)

            val result = Intent().apply {
                putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, appWidgetId)
            }
            setResult(RESULT_OK, result)
            finish()
        }
    }
}
