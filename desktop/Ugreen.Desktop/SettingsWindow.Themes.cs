using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Media;
using Windows.ApplicationModel.DataTransfer;
using Windows.Storage.Pickers;

namespace Ugreen.Desktop;

/// <summary>
/// 主题导入、删除的确认与文件选择归设置窗口；后台操作和退出等待由主窗口持有。
/// AI 指引仅使用离线文本和模板，不调用在线服务。浮层关闭后恢复入口焦点。
/// </summary>
public sealed partial class SettingsWindow
{
    private readonly List<ToggleButton> _importedCards = [];
    private ContentDialog? _themeReplaceDialog;
    private ContentDialog? _themeDeleteDialog;
    private static string ThemeHelpFile(string name) => Path.Combine(AppContext.BaseDirectory, "Assets", "ThemeKit", name);

    private async void ImportTheme_Click(object sender, RoutedEventArgs e)
    {
        try
        {
            var picker = new FileOpenPicker();
            WinRT.Interop.InitializeWithWindow.Initialize(picker, WinRT.Interop.WindowNative.GetWindowHandle(this));
            picker.FileTypeFilter.Add(".ugtheme"); picker.FileTypeFilter.Add(".zip");
            if (await picker.PickSingleFileAsync() is { } file && !_closed)
                await _owner.ImportThemeAsync(file.Path, ConfirmThemeReplaceAsync);
        }
        catch (Exception ex) { if (!_closed) Feedback($"导入失败：{ex.Message}"); }
    }
    private async Task<bool> ConfirmThemeReplaceAsync(ThemeDefinition previous)
    {
        if (_closed) return false;
        _themeReplaceDialog = new ContentDialog {
            XamlRoot = SettingsRoot.XamlRoot, RequestedTheme = SettingsShell.ActualTheme,
            Title = "替换主题？", Content = $"已有“{previous.Name}”。替换后更新配色和素材。",
            PrimaryButtonText = "替换", CloseButtonText = "取消", DefaultButton = ContentDialogButton.Close
        };
        try { return await _themeReplaceDialog.ShowAsync() == ContentDialogResult.Primary; }
        finally { _themeReplaceDialog = null; }
    }
    private async void DeleteTheme_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not Button { Tag: string id } button) return;
        var index = _importedCards.FindIndex(c => (string)c.Tag == id);
        var removed = await _owner.DeleteThemeAsync(id, ConfirmThemeDeleteAsync);
        if (_closed) return;
        if (!removed) button.Focus(FocusState.Programmatic);
        else if (_importedCards.Count > 0) _importedCards[Math.Clamp(index, 0, _importedCards.Count - 1)].Focus(FocusState.Programmatic);
        else ImportTheme.Focus(FocusState.Programmatic);
    }
    private async Task<bool> ConfirmThemeDeleteAsync(ThemeDefinition theme)
    {
        if (_closed) return false;
        var content = $"删除“{theme.Name}”？原始主题包会保留，可再次导入。";
        if (Settings.ThemeId == theme.Id) content += "\n删除后切回“默认 · 跟随系统”，保留自定义背景和透明度。";
        _themeDeleteDialog = new ContentDialog {
            XamlRoot = SettingsRoot.XamlRoot, RequestedTheme = SettingsShell.ActualTheme,
            Title = "删除主题？", Content = content,
            PrimaryButtonText = "删除", CloseButtonText = "取消", DefaultButton = ContentDialogButton.Close
        };
        try { return await _themeDeleteDialog.ShowAsync() == ContentDialogResult.Primary; }
        finally { _themeDeleteDialog = null; }
    }
    private void RebuildImportedThemes()
    {
        if (_closed) return;
        _importedCards.Clear(); ImportedThemeCards.Children.Clear();
        Grid? row = null;
        foreach (var theme in _owner.Themes.Imported)
        {
            var column = _importedCards.Count % 2;
            if (column == 0)
            {
                row = new Grid { ColumnSpacing = 8 };
                row.ColumnDefinitions.Add(new ColumnDefinition()); row.ColumnDefinitions.Add(new ColumnDefinition());
                ImportedThemeCards.Children.Add(row);
            }
            var thumbnail = new Image { Stretch = Stretch.UniformToFill };
            var preview = new Border { Height = 44, CornerRadius = new CornerRadius(4), Child = thumbnail,
                Background = new SolidColorBrush(Windows.UI.Color.FromArgb(255, Convert.ToByte(theme.Manifest.Colors.Background[1..3], 16), Convert.ToByte(theme.Manifest.Colors.Background[3..5], 16), Convert.ToByte(theme.Manifest.Colors.Background[5..7], 16))) };
            var content = new StackPanel { Spacing = 4 };
            content.Children.Add(preview);
            content.Children.Add(new TextBlock { Text = theme.Name, FontSize = 14, TextTrimming = TextTrimming.CharacterEllipsis });
            content.Children.Add(new TextBlock { Text = theme.Manifest.Mode == "dark" ? "导入主题 · 深色" : "导入主题 · 浅色", Style = (Style)Application.Current.Resources["Description"] });
            var card = new ToggleButton { Tag = theme.Id, Content = content, Style = (Style)SettingsShell.Resources["ThemeCardStyle"], IsChecked = Settings.ThemeId == theme.Id };
            AutomationProperties.SetName(card, theme.Name); AutomationProperties.SetAutomationId(card, "Theme_" + theme.Id[8..]);
            ToolTipService.SetToolTip(card, theme.Name);
            card.Checked += ThemeCard_Click; card.Unchecked += ThemeCard_Click;
            // 删除按钮与选择按钮是同级控件，保留原生键盘操作，点击删除不会切换主题。
            var container = new Grid(); Grid.SetColumn(container, column); container.Children.Add(card);
            var delete = new Button { Tag = theme.Id, Style = (Style)SettingsShell.Resources["FolderActionButton"],
                HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(8),
                Content = new FontIcon { Glyph = "\uE74D", FontSize = 16 } };
            AutomationProperties.SetName(delete, "删除主题：" + theme.Name);
            AutomationProperties.SetAutomationId(delete, "DeleteTheme_" + theme.Id[8..]);
            ToolTipService.SetToolTip(delete, "删除主题：" + theme.Name); delete.Click += DeleteTheme_Click;
            container.Children.Add(delete); row!.Children.Add(container); _importedCards.Add(card);
            if (theme.Manifest.Background is { } background) _ = LoadImportedThumbnailAsync(theme, background, thumbnail, card);
        }
        UpdateAppearanceFields();
    }
    private async Task LoadImportedThumbnailAsync(ThemeDefinition theme, string path, Image image, ToggleButton card)
    {
        try
        {
            var bitmap = await WindowAppearance.LoadBitmapAsync(theme.Asset(path), 480);
            if (!_closed && _importedCards.Contains(card)) image.Source = bitmap;
        }
        catch (Exception ex) { if (!_closed && _importedCards.Contains(card)) Feedback($"主题预览不可用：{ex.Message}"); }
    }
    private void UpdateThemedLogo()
    {
        SettingsTitleBar.IconSource = _owner.Visuals.Image("window-logo") is { } image ?
            new ImageIconSource { ImageSource = image } :
            new BitmapIconSource { UriSource = new Uri("ms-appx:///Assets/normal.png"), ShowAsMonochrome = false };
    }
    private async void CopyThemePrompt_Click(object sender, RoutedEventArgs e)
    {
        try
        {
            var data = new DataPackage(); data.SetText(File.ReadAllText(ThemeHelpFile("prompt.txt")));
            // 剪贴板监听程序可能短暂占用句柄；仅对此可重现的占用错误作短暂重试。
            for (var attempt = 0; attempt < 3 && !_closed; attempt++)
            {
                try { Clipboard.SetContent(data); Clipboard.Flush(); Feedback("提示词已复制"); return; }
                catch (System.Runtime.InteropServices.COMException ex) when (ex.HResult == unchecked((int)0x800401D0))
                {
                    if (attempt == 2) { Feedback("剪贴板正忙，请重试"); return; }
                    await Task.Delay(50);
                }
            }
        }
        catch (Exception ex) { Feedback($"复制失败：{ex.Message}"); }
    }
    private async void OpenThemeGuide_Click(object sender, RoutedEventArgs e)
    {
        try
        {
            var file = await Windows.Storage.StorageFile.GetFileFromPathAsync(ThemeHelpFile("guide.html"));
            if (!await Windows.System.Launcher.LaunchFileAsync(file)) Feedback("教程无法打开，请检查浏览器");
        }
        catch (Exception ex) { Feedback($"教程无法打开：{ex.Message}"); }
    }
    private async void SaveThemeTemplate_Click(object sender, RoutedEventArgs e)
    {
        try
        {
            AiThemeHelp.Hide();
            var picker = new FileSavePicker { SuggestedFileName = "主题制作模板" };
            picker.FileTypeChoices.Add("ZIP 模板", [".zip"]);
            WinRT.Interop.InitializeWithWindow.Initialize(picker, WinRT.Interop.WindowNative.GetWindowHandle(this));
            if (await picker.PickSaveFileAsync() is { } file && !_closed)
            {
                // 只复制离线模板；不借保存入口写入主题目录或改变当前外观。
                File.Copy(ThemeHelpFile("template.zip"), file.Path, true);
                Feedback("模板已保存");
            }
        }
        catch (Exception ex) { if (!_closed) Feedback($"保存失败：{ex.Message}"); }
    }
}
