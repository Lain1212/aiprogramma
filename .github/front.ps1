# На свежей Windows 11 всё загораживает предложение войти в учётную запись, а за ним поиск.
Add-Type -Namespace Win -Name Api -MemberDefinition '[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow(); [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, out uint id);'
foreach ($try in 1..5) {
  $id = [uint32]0
  $null = [Win.Api]::GetWindowThreadProcessId([Win.Api]::GetForegroundWindow(), [ref]$id)
  $front = Get-Process -Id $id
  "Впереди $($front.ProcessName)"
  if ($front.ProcessName -notin 'WWAHost', 'SearchHost', 'SearchApp', 'StartMenuExperienceHost', 'ShellExperienceHost') { break }
  Stop-Process $front -Force
  Start-Sleep 3
}
