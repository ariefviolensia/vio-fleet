' Muse Team Hub - nyala saat logon kalau mati. Jendela tersembunyi.
' Cabut autostart: hapus file ini dari folder Startup.
Dim sh, fso, pyw, skrip
Set sh = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")
skrip = sh.ExpandEnvironmentStrings("%USERPROFILE%\arif-hub\nyalakan-hub.pyw")
pyw = sh.ExpandEnvironmentStrings("%LOCALAPPDATA%\Programs\Python\Python312\pythonw.exe")
If Not fso.FileExists(pyw) Then pyw = "pythonw.exe"
If fso.FileExists(skrip) Then
  sh.Run """" & pyw & """ """ & skrip & """", 0, False
End If
