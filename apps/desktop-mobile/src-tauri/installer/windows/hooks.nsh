!macro NSIS_HOOK_PREINSTALL
  nsExec::ExecToLog 'taskkill /F /IM loom.exe'
!macroend

!macro NSIS_HOOK_POSTINSTALL
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="AgentLoom (LAN Only - Port 18790)"'
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="AgentLoom (LAN Only - Port 18790)" dir=in action=allow protocol=TCP localport=18790 remoteip=LocalSubnet,192.168.0.0/16,10.0.0.0/8,172.16.0.0/12 profile=any'
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="AgentLoom Discovery (LAN Only - UDP 18791)"'
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="AgentLoom Discovery (LAN Only - UDP 18791)" dir=in action=allow protocol=UDP localport=18791 remoteip=LocalSubnet,192.168.0.0/16,10.0.0.0/8,172.16.0.0/12 profile=any'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToLog 'taskkill /F /IM loom.exe'
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="AgentLoom (LAN Only - Port 18790)"'
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="AgentLoom Discovery (LAN Only - UDP 18791)"'
!macroend
