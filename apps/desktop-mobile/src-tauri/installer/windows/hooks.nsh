!macro NSIS_HOOK_PREINSTALL
  nsExec::ExecToLog 'taskkill /F /IM agentloom-desktop-mobile.exe'
  nsExec::ExecToLog 'taskkill /F /IM loom.exe'
  Sleep 400
!macroend

!macro NSIS_HOOK_POSTINSTALL
  nsExec::ExecToLog `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -Command "$p = '$INSTDIR\loom.exe'; $lan = @('LocalSubnet','192.168.0.0/16','10.0.0.0/8','172.16.0.0/12','100.64.0.0/10'); $defs = @(@{N='AgentLoom-LAN-In-TCP-18790';D='AgentLoom (LAN Only - Port 18790)';Pr='TCP';Po='18790'},@{N='AgentLoom-LAN-In-UDP-18791';D='AgentLoom Discovery (LAN Only - UDP 18791)';Pr='UDP';Po='18791'},@{N='AgentLoom-LAN-In-UDP-5353';D='AgentLoom mDNS (LAN Only - UDP 5353)';Pr='UDP';Po='5353'}); foreach ($r in $defs) { if (Get-NetFirewallRule -Name $r.N -ErrorAction SilentlyContinue) { Set-NetFirewallRule -Name $r.N -NewDisplayName $r.D -Enabled True -Direction Inbound -Action Allow -Program $p -Protocol $r.Pr -LocalPort $r.Po -RemoteAddress $lan -Profile Any | Out-Null } else { New-NetFirewallRule -Name $r.N -DisplayName $r.D -Direction Inbound -Action Allow -Program $p -Protocol $r.Pr -LocalPort $r.Po -RemoteAddress $lan -Profile Any | Out-Null } }"`
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToLog 'taskkill /F /IM agentloom-desktop-mobile.exe'
  nsExec::ExecToLog 'taskkill /F /IM loom.exe'
  Sleep 400
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  nsExec::ExecToLog `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -Command "foreach ($n in @('AgentLoom-LAN-In-TCP-18790','AgentLoom-LAN-In-UDP-18791','AgentLoom-LAN-In-UDP-5353')) { Remove-NetFirewallRule -Name $n -ErrorAction SilentlyContinue }"`
!macroend
