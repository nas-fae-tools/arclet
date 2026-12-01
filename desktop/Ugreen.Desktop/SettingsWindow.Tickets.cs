using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Input;
using System.Globalization;

namespace Ugreen.Desktop;

public sealed partial class SettingsWindow
{
    private bool _ticketBusy;
    private bool _syncTicketResume;
    private bool _syncTicketComparison;
    private bool _ticketLogging, _syncTicketGap, _ticketGapDirty, _ticketGapSaving;
    private bool _ticketGapLoaded;
    private readonly DispatcherTimer _ticketGapTimer = new() { Interval = TimeSpan.FromMilliseconds(300) };
    private int? _ticketGapPending;
    private long _ticketGapEditVersion;
    private Task _ticketGapWork = Task.CompletedTask;
    private string _ticketAccountError = "";

    internal void UpdateTicketAccount()
    {
        if (_closed) return;
        var client = _owner.Tickets;
        var signedIn = client?.SignedIn == true;
        TicketAccountHeader.Visibility = signedIn ? Visibility.Visible : Visibility.Collapsed;
        TicketStatus.Text = signedIn ? $"{client!.Username} · 已登录" : "";
        ToolTipService.SetToolTip(TicketStatus, signedIn ? TicketStatus.Text : null);
        var accountError = _ticketAccountError.Length > 0 ? _ticketAccountError
            : !signedIn && client?.AccountStatus is { } status && status != "未登录" ? status : "";
        TicketAccountFeedback.Text = accountError;
        TicketAccountFeedback.Visibility = accountError.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        TicketLoginFields.Visibility = signedIn ? Visibility.Collapsed : Visibility.Visible;
        TicketLogout.Visibility = signedIn ? Visibility.Visible : Visibility.Collapsed;
        TicketUsername.IsEnabled = TicketPassword.IsEnabled = TicketRemember.IsEnabled = TicketLogin.IsEnabled = !_ticketBusy && (client != null || _owner.IsPreview);
        TicketLogout.IsEnabled = !_ticketBusy;
        TicketLoginProgress.IsActive = _ticketLogging;
        TicketLoginProgress.Visibility = _ticketLogging ? Visibility.Visible : Visibility.Collapsed;
        TicketLoginLabel.Text = _ticketLogging ? "登录中" : "登录";
        TicketGap.IsEnabled = _owner.RuntimeReady;
        UpdateTicketGapButtons();
        TicketResumeReminder.IsEnabled = !_ticketBusy && _owner.RuntimeReady;
        SyncTicketComparison();
        if (!_ticketBusy)
        {
            _syncTicketResume = true;
            try { TicketResumeReminder.IsOn = Settings.TicketResumeReminderEnabled; }
            finally { _syncTicketResume = false; }
        }
        // 核心回包会触发共享模型刷新，不能覆盖较新的输入或尚未完成的提交。
        if (!_ticketGapDirty && !_ticketGapSaving) SyncTicketGap();
    }

    private IEnumerable<ToggleButton> ExcludedButtons => TicketExcludedButtons.Children.OfType<ToggleButton>();
    private void SyncTicketComparison()
    {
        _syncTicketComparison = true;
        try
        {
            RadioMenuFlyoutItem[] modes = [TicketSameShift, TicketAllOnline, TicketExcludeShifts];
            var selected = Array.FindIndex(modes, x => (string)x.Tag == Settings.TicketComparisonMode);
            UpdateChoiceMenu(TicketComparisonMode, "接待比较范围", selected, modes);
            var comparison = _owner.Tickets is { SignedIn: true } client
                ? client.Comparison(Settings.TicketComparisonMode, Settings.TicketExcludedShifts) : null;
            if (comparison?.Available == true)
            {
                TicketComparisonMode.Content = $"{modes[Math.Max(0, selected)].Text} · {comparison.Names.Length} 人";
                AutomationProperties.SetName(TicketComparisonMode, $"接待比较范围：{TicketComparisonMode.Content}");
            }
            ToolTipService.SetToolTip(TicketComparisonMode, comparison?.Available == true && comparison.Names.Length == 0 ? "暂无可比较的在线同事" : null);
            var error = comparison is { Available: false } && _owner.Tickets?.ComparisonLoading == false ? comparison.Error : "";
            TicketComparisonWarning.Visibility = error.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
            TicketComparisonError.Text = error;
            ToolTipService.SetToolTip(TicketComparisonWarning, error);
            AutomationProperties.SetHelpText(TicketComparisonWarning, error);
            if (error.Length == 0) TicketComparisonWarning.Flyout.Hide();
            TicketComparisonMode.IsEnabled = !_ticketBusy && _owner.RuntimeReady;
            TicketExcludedPanel.Visibility = Settings.TicketComparisonMode == "exclude_shifts" ? Visibility.Visible : Visibility.Collapsed;
            foreach (var button in ExcludedButtons)
            {
                button.IsChecked = Settings.TicketExcludedShifts.Contains((string)button.Tag);
                button.IsEnabled = !_ticketBusy && _owner.RuntimeReady;
            }
        }
        finally { _syncTicketComparison = false; }
    }
    private async void TicketComparisonMode_Click(object sender, RoutedEventArgs e)
    {
        if (!_ready || _syncTicketComparison || _ticketBusy || sender is not RadioMenuFlyoutItem item) return;
        await SaveTicketComparison((string)item.Tag, Settings.TicketExcludedShifts);
    }
    private async void TicketExcluded_Click(object sender, RoutedEventArgs e)
    {
        if (!_ready || _syncTicketComparison || _ticketBusy) return;
        await SaveTicketComparison(Settings.TicketComparisonMode, ExcludedButtons.Where(x => x.IsChecked == true).Select(x => (string)x.Tag).ToArray());
    }
    private async Task SaveTicketComparison(string mode, string[] excluded)
    {
        _ticketBusy = true; TicketFeedbackText("");
        TicketComparisonMode.IsEnabled = false;
        foreach (var button in ExcludedButtons) button.IsEnabled = false;
        try
        {
            // 控件先显示待保存选择，模型只接受核心成功响应；失败恢复原值。
            if (_owner.IsPreview) { Settings.TicketComparisonMode = mode; Settings.TicketExcludedShifts = excluded; }
            else await _owner.SaveSettingsAsync(ticketMode: mode, ticketExcluded: excluded);
        }
        catch (Exception ex) { TicketFeedbackText(ex.Message); }
        finally { _ticketBusy = false; UpdateTicketAccount(); }
    }

    private void TicketFeedbackText(string text)
    {
        if (_closed) return;
        TicketFeedback.Text = text;
        TicketFeedback.Visibility = text.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
    }

    private async void TicketLogin_Click(object sender, RoutedEventArgs e)
    {
        if (_ticketBusy) return;
        _ticketBusy = _ticketLogging = true; _ticketAccountError = ""; UpdateTicketAccount();
        try
        {
            // 密码只用于本次请求，点击后立即清空控件；不经过核心配置或日志。
            var secret = TicketPassword.Password;
            TicketPassword.Password = "";
            if (_owner.IsPreview) _ticketAccountError = "预览模式不执行登录。";
            else if (_owner.Tickets is { } client) await client.LoginAsync(TicketUsername.Text, secret, TicketRemember.IsChecked == true);
        }
        catch (OperationCanceledException) { _ticketAccountError = "登录已取消。"; }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { _ticketAccountError = ex.Message; }
        finally { _ticketBusy = _ticketLogging = false; UpdateTicketAccount(); }
    }

    private void TicketGap_Loaded(object sender, RoutedEventArgs e)
    {
        if (_ticketGapLoaded) return;
        _ticketGapLoaded = true;
        _ticketGapTimer.Tick += (_, _) => SubmitTicketGap(false);
        if (!_ticketGapDirty && !_ticketGapSaving) SyncTicketGap();
    }

    private void TicketGapAlignment_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (!_ready || TicketGapIncreaseGlyph.ActualWidth <= 0) return;
        // 以加号字形的原生留白统一右侧内容边缘，保留 32px 命中区和等距步进布局。
        // 使用正向留白，不把按钮移到父容器之外，避免可见但无法点击的区域。
        var inset = Math.Max(0, (TicketGapIncrease.ActualWidth - TicketGapIncreaseGlyph.ActualWidth) / 2);
        TicketResumeReminder.Margin = new Thickness(0, 0, inset, 0);
        // 登录表单整体使用同一右侧留白，避免只缩进按钮而让密码框突出。
        TicketLoginFields.Margin = new Thickness(0, 0, inset, 0);
        TicketLogout.Padding = new Thickness(0, 4, inset, 4);
        TicketComparisonMode.Padding = new Thickness(0, 0, inset, 0);
    }

    private void SyncTicketGap()
    {
        _syncTicketGap = true;
        try
        {
            TicketGap.Text = Settings.TicketReminderGap.ToString(CultureInfo.CurrentCulture);
            UpdateTicketGapButtons();
        }
        finally { _syncTicketGap = false; }
    }

    private void TicketGap_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (!_ready || _syncTicketGap || _closed) return;
        UpdateTicketGapButtons();
        _ticketGapDirty = true; _ticketGapEditVersion++;
        _ticketGapTimer.Stop(); _ticketGapTimer.Start();
    }

    private bool TryTicketGap(out int value) => int.TryParse(TicketGap.Text.Trim(), NumberStyles.None, CultureInfo.CurrentCulture, out value) && value is >= 0 and <= 100;

    private void UpdateTicketGapButtons()
    {
        var value = TryTicketGap(out var current) ? current : Settings.TicketReminderGap;
        TicketGapDecrease.IsEnabled = TicketGap.IsEnabled && value > 0;
        TicketGapIncrease.IsEnabled = TicketGap.IsEnabled && value < 100;
        ToolTipService.SetToolTip(TicketGap, value == 0 ? "已关闭接待差值提醒" : "0 关闭接待差值提醒；1–100 设置提醒阈值");
    }

    private void TicketGap_Step(object sender, RoutedEventArgs e) => StepTicketGap((string)((Button)sender).Tag == "1" ? 1 : -1);

    private void TicketGap_KeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key is Windows.System.VirtualKey.Up or Windows.System.VirtualKey.Down)
        {
            StepTicketGap(e.Key == Windows.System.VirtualKey.Up ? 1 : -1);
            e.Handled = true;
        }
        else if (e.Key == Windows.System.VirtualKey.Enter)
        {
            SubmitTicketGap(true);
            e.Handled = true;
        }
    }

    private void StepTicketGap(int delta)
    {
        if (!_ready || _closed || !TicketGap.IsEnabled) return;
        var value = TryTicketGap(out var current) ? current : Settings.TicketReminderGap;
        var next = Math.Clamp(value + delta, 0, 100);
        _syncTicketGap = true;
        try { TicketGap.Text = next.ToString(CultureInfo.CurrentCulture); UpdateTicketGapButtons(); }
        finally { _syncTicketGap = false; }
        _ticketGapEditVersion++;
        _ticketGapDirty = false; _ticketGapTimer.Stop();
        QueueTicketGap(next);
    }

    private void TicketGap_LostFocus(object sender, RoutedEventArgs e) => SubmitTicketGap(true);

    private void SubmitTicketGap(bool finishEdit)
    {
        _ticketGapTimer.Stop();
        if (!_ticketGapDirty) return;
        if (TryTicketGap(out var value))
        {
            _ticketGapDirty = false;
            QueueTicketGap(value);
        }
        else if (finishEdit)
        {
            _ticketGapDirty = false;
            SyncTicketGap();
            TicketFeedbackText("接待差值阈值需为 0–100 的整数，0 表示关闭。");
        }
    }

    private void QueueTicketGap(int value)
    {
        _ticketGapPending = value;
        if (!_ticketGapSaving) _ticketGapWork = SavePendingTicketGapAsync();
    }

    private async Task SavePendingTicketGapAsync()
    {
        _ticketGapSaving = true;
        try
        {
            // 同时最多一个阈值请求，保存期间的新输入只保留最后一项；失败不丢弃更新的候选值。
            while (_ticketGapPending is { } value)
            {
                _ticketGapPending = null;
                var version = _ticketGapEditVersion;
                if (value == Settings.TicketReminderGap) continue;
                TicketFeedbackText("");
                try
                {
                    if (_owner.IsPreview) Settings.TicketReminderGap = value;
                    else await _owner.SaveSettingsAsync(ticketGap: value);
                }
                catch (Exception ex)
                {
                    if (version == _ticketGapEditVersion) TicketFeedbackText($"保存阈值失败：{ex.Message}");
                }
            }
        }
        finally
        {
            _ticketGapSaving = false;
            if (!_closed && !_ticketGapDirty) SyncTicketGap();
        }
    }

    internal Task FlushTicketGapAsync()
    {
        // UIA/窗口关闭可能先于 TextChanged 回调，关闭前直接读取当前可见输入。
        if (TicketGap.Text != Settings.TicketReminderGap.ToString(CultureInfo.CurrentCulture)) _ticketGapDirty = true;
        SubmitTicketGap(true);
        return _ticketGapWork;
    }

    private void CloseTicketSettings()
    {
        // 设置窗口关闭不取消已确认的配置；应用退出另外等待此任务后才关闭核心。
        _owner.ClosedTicketSettingsSave = Task.WhenAll(_owner.ClosedTicketSettingsSave, FlushTicketGapAsync());
        _ticketGapTimer.Stop();
    }

    private async void TicketLogout_Click(object sender, RoutedEventArgs e)
    {
        if (_ticketBusy) return;
        _ticketBusy = true; _ticketAccountError = ""; UpdateTicketAccount();
        try
        {
            if (_owner.Tickets is { } client) await client.LogoutAsync();
            TicketRemember.IsChecked = false;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        { _ticketAccountError = "本地会话清除失败，请检查数据目录权限后重试：" + ex.Message; }
        finally { _ticketBusy = false; UpdateTicketAccount(); }
    }

    private async void TicketResumeReminder_Toggled(object sender, RoutedEventArgs e)
    {
        if (!_ready || _syncTicketResume || _ticketBusy) return;
        var enabled = TicketResumeReminder.IsOn;
        _ticketBusy = true; TicketFeedbackText(""); UpdateTicketAccount();
        try
        {
            // 先提交核心，成功后才发布共享配置；关闭失败时也不能提前取消原有提醒。
            if (_owner.IsPreview) Settings.TicketResumeReminderEnabled = enabled;
            else await _owner.SaveSettingsAsync(ticketResume: enabled);
        }
        catch (Exception ex) { TicketFeedbackText(ex.Message); }
        finally { _ticketBusy = false; UpdateTicketAccount(); }
    }
}
