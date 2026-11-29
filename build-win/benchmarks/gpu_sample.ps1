$all = @(Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name)
$roots = @($all | Where-Object { $_.Name -eq 'siyecao-tv.exe' })
'ROOTS ' + (($roots | ForEach-Object { $_.ProcessId }) -join ',') + ' of ' + $all.Count + ' procs'
if ($roots.Count -eq 0) { exit }
$fam = @($roots | ForEach-Object { [int]$_.ProcessId }); $i = 0
while ($i -lt $fam.Count) { $p = $fam[$i]; foreach ($c in $all) { if ($c.ParentProcessId -eq $p -and $fam -notcontains [int]$c.ProcessId) { $fam += [int]$c.ProcessId } }; $i++ }
'FAMILY ' + (($all | Where-Object { $fam -contains [int]$_.ProcessId } | ForEach-Object { $_.Name + ':' + $_.ProcessId }) -join ',')
$peak = @{}
for ($n = 0; $n -lt 5; $n++) {
  $s = (Get-Counter '\GPU Engine(*)\Utilization Percentage' -ErrorAction SilentlyContinue).CounterSamples
  $tot = @{}
  foreach ($x in $s) {
    if ($x.InstanceName -match '^pid_(\d+)_.*engtype_(.+)$' -and $fam -contains [int]$Matches[1]) {
      $k = $Matches[2]; if (-not $tot.ContainsKey($k)) { $tot[$k] = 0.0 }; $tot[$k] += $x.CookedValue
    }
  }
  foreach ($k in $tot.Keys) { if (-not $peak.ContainsKey($k) -or $tot[$k] -gt $peak[$k]) { $peak[$k] = $tot[$k] } }
  Start-Sleep -Milliseconds 700
}
'PEAK_BY_ENGINE ' + (($peak.GetEnumerator() | Sort-Object Name | ForEach-Object { $_.Name + '=' + [math]::Round($_.Value,1) }) -join '; ')
