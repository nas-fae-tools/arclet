using Microsoft.UI.Xaml;

namespace Ugreen.Desktop;

public sealed partial class SettingsWindow
{
    private bool _ticketBusy;
    private bool _syncTicketResume;
    private int _ticketGapSource = 2;

    internal void UpdateTicketAccount()
    {
        if (_closed) return;
        var client = _owner.Tickets;
        var signedIn = client?.SignedIn == true;
        TicketStatus.Text = _owner.IsPreview ? "界面预览，不连接工单系统或保存登录信息。" : client?.AccountStatus ?? "工单系统为可选功能，正在准备登录。";
        if (signedIn && client != null)
        {
            var display = client.Display(Settings.TicketReminderGap, resumeReminderEnabled: Settings.TicketResumeReminderEnabled);
            TicketStatus.Text += "\n" + display.Shift.Title + "\n" + display.Reception.Text;
            if (display.Reception.SelfOffline) TicketStatus.Text += "\n当前离线，暂停接待";
            if (client.ScheduleError.Length > 0) TicketStatus.Text += "\n" + client.ScheduleError;
            if (client.StatisticsError.Length > 0) TicketStatus.Text += "\n" + client.StatisticsError;
        }
        TicketLoginFields.Visibility = signedIn ? Visibility.Collapsed : Visibility.Visible;
        TicketLogout.Visibility = signedIn ? Visibility.Visible : Visibility.Collapsed;
        TicketUsername.IsEnabled = TicketPassword.IsEnabled = TicketRemember.IsEnabled = TicketLogin.IsEnabled = !_ticketBusy && (client != null || _owner.IsPreview);
        TicketLogout.IsEnabled = !_ticketBusy;
        TicketGap.IsEnabled = TicketSave.IsEnabled = !_ticketBusy && _owner.RuntimeReady;
        TicketResumeReminder.IsEnabled = !_ticketBusy && _owner.RuntimeReady;
        if (!_ticketBusy)
        {
            _syncTicketResume = true;
            try { TicketResumeReminder.IsOn = Settings.TicketResumeReminderEnabled; }
            finally { _syncTicketResume = false; }
        }
        // 定时刷新账号状态时保留尚未保存的阈值，仅在已保存配置变化后同步。
        if (_ticketGapSource != Settings.TicketReminderGap)
        {
            _ticketGapSource = Settings.TicketReminderGap;
            TicketGap.Value = _ticketGapSource;
        }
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
        _ticketBusy = true; TicketFeedbackText(""); UpdateTicketAccount();
        try
        {
            // 密码只用于本次请求，点击后立即清空控件；不经过核心配置或日志。
            var secret = TicketPassword.Password;
            TicketPassword.Password = "";
            if (_owner.IsPreview) TicketFeedbackText("预览模式不执行登录。");
            else if (_owner.Tickets is { } client) await client.LoginAsync(TicketUsername.Text, secret, TicketRemember.IsChecked == true);
        }
        catch (OperationCanceledException) { TicketFeedbackText("登录已取消。"); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { TicketFeedbackText(ex.Message); }
        finally { _ticketBusy = false; UpdateTicketAccount(); }
    }

    private async void TicketSave_Click(object sender, RoutedEventArgs e)
    {
        if (_ticketBusy) return;
        _ticketBusy = true; TicketFeedbackText(""); UpdateTicketAccount();
        try
        {
            var value = TicketGap.Value;
            if (!double.IsFinite(value) || value < 1 || value > int.MaxValue || value != Math.Truncate(value))
                throw new IOException("接待差值阈值需为正整数。");
            if (_owner.IsPreview) Settings.TicketReminderGap = (int)value;
            else await _owner.SaveSettingsAsync(ticketGap: (int)value);
        }
        catch (Exception ex)
        {
            TicketGap.Value = Settings.TicketReminderGap;
            TicketFeedbackText(ex.Message);
        }
        finally { _ticketBusy = false; UpdateTicketAccount(); }
    }

    private async void TicketLogout_Click(object sender, RoutedEventArgs e)
    {
        if (_ticketBusy) return;
        _ticketBusy = true; TicketFeedbackText(""); UpdateTicketAccount();
        try
        {
            if (_owner.Tickets is { } client) await client.LogoutAsync();
            TicketRemember.IsChecked = false;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        { TicketFeedbackText("本地会话清除失败，请检查数据目录权限后重试：" + ex.Message); }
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
