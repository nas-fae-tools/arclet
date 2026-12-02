using System.Globalization;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;

namespace Ugreen.Desktop;

public sealed partial class SettingsWindow
{
    private bool _syncCloudAccount;
    private bool _cloudSerialDirty;

    internal void UpdateCloudAccount()
    {
        if (_closed) return;
        var client = _owner.CloudClient;
        CloudAccountHeader.Visibility = client.SignedIn ? Visibility.Visible : Visibility.Collapsed;
        CloudLoginFields.Visibility = client.SignedIn ? Visibility.Collapsed : Visibility.Visible;
        CloudAccountStatus.Text = client.Session is { } session ? $"{session.Username} · 已登录" : "";
        ToolTipService.SetToolTip(CloudAccountStatus, CloudAccountStatus.Text);
        CloudLogin.IsEnabled = CloudLogout.IsEnabled = CloudRemember.IsEnabled = _owner.CloudAccountEditable;
        CloudLogin.Content = _owner.CloudAccountBusy ? "登录中…" : "登录";
        CloudAccountFeedback.Text = _owner.CloudAccountStatus;
        CloudAccountFeedback.Visibility = CloudAccountFeedback.Text.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
        _syncCloudAccount = true;
        try
        {
            CloudRemember.IsOn = _owner.CloudRemember;
            CloudDays.SelectedIndex = Settings.CloudQueryDays switch { 3 => 1, 7 => 2, _ => 0 };
            CloudDefaultType.SelectedIndex = Settings.CloudListType switch { "" => 1, "client" => 2, "player" => 3, _ => 0 };
            if (!_cloudSerialDirty) CloudSerialLimit.Text = Settings.CloudSerialHistoryLimit.ToString(CultureInfo.CurrentCulture);
            CloudDays.IsEnabled = CloudDefaultType.IsEnabled = CloudExpand.IsEnabled = CloudSerialLimit.IsEnabled = _owner.RuntimeReady;
            UpdateCloudSerialButtons();
        }
        finally { _syncCloudAccount = false; }
    }

    private void CloudLogin_Click(object sender, RoutedEventArgs e) => _owner.LoginCloudAccount(this, SettingsShell.RequestedTheme);
    private void CloudDefaults_Changed(object sender, SelectionChangedEventArgs e)
    {
        if (!_ready || _syncCloudAccount) return;
        if (ReferenceEquals(sender, CloudDays) && CloudDays.SelectedItem is ComboBoxItem { Tag: string days } && int.TryParse(days, out var value)) Settings.CloudQueryDays = value;
        if (ReferenceEquals(sender, CloudDefaultType) && CloudDefaultType.SelectedItem is ComboBoxItem) Settings.CloudListType = CloudLogDefaults.TypeForIndex(CloudDefaultType.SelectedIndex);
    }
    private void CloudLogout_Click(object sender, RoutedEventArgs e) => _owner.LogoutCloudAccount();
    private bool TryCloudSerialLimit(out int value) => int.TryParse(CloudSerialLimit.Text.Trim(), NumberStyles.None,
        CultureInfo.CurrentCulture, out value) && ProAdminRecentSerials.ValidLimit(value);
    private void UpdateCloudSerialButtons()
    {
        var value = TryCloudSerialLimit(out var current) ? current : Settings.CloudSerialHistoryLimit;
        CloudSerialDecrease.IsEnabled = CloudSerialLimit.IsEnabled && value > 0;
        CloudSerialIncrease.IsEnabled = CloudSerialLimit.IsEnabled && value < 10;
        ToolTipService.SetToolTip(CloudSerialLimit, value == 0 ? "未启用序列号历史" : "0 不启用序列号历史；1–10 保留最近使用的设备");
    }
    private void CloudSerialLimit_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (!_ready || _syncCloudAccount) return;
        _cloudSerialDirty = true; UpdateCloudSerialButtons();
    }
    private void CommitCloudSerialLimit()
    {
        if (!_ready || _closed) return;
        // 手动输入只在确认时保存，避免把输入 10 的中间值 1 提前落盘并裁剪历史。
        _cloudSerialDirty = false;
        if (TryCloudSerialLimit(out var value)) Settings.CloudSerialHistoryLimit = value;
        else Feedback("序列号历史数量需为 0–10 的整数，0 表示不启用。");
        UpdateCloudAccount();
    }
    private void CloudSerialLimit_LostFocus(object sender, RoutedEventArgs e) => CommitCloudSerialLimit();
    private void CloudSerialLimit_Step(object sender, RoutedEventArgs e) => StepCloudSerialLimit((string)((Button)sender).Tag == "1" ? 1 : -1);
    private void StepCloudSerialLimit(int delta)
    {
        if (!_ready || _closed || !CloudSerialLimit.IsEnabled) return;
        var value = TryCloudSerialLimit(out var current) ? current : Settings.CloudSerialHistoryLimit;
        _cloudSerialDirty = false;
        Settings.CloudSerialHistoryLimit = Math.Clamp(value + delta, 0, 10);
        UpdateCloudAccount();
    }
    private void CloudSerialLimit_KeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key is Windows.System.VirtualKey.Up or Windows.System.VirtualKey.Down)
        {
            StepCloudSerialLimit(e.Key == Windows.System.VirtualKey.Up ? 1 : -1); e.Handled = true;
        }
        else if (e.Key == Windows.System.VirtualKey.Enter) { CommitCloudSerialLimit(); e.Handled = true; }
    }
    private void CloudRemember_Changed(object sender, RoutedEventArgs e)
    {
        if (!_ready || _syncCloudAccount) return;
        _owner.RememberCloudAccount(CloudRemember.IsOn == true);
    }
}
