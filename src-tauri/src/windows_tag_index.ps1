$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$db = New-Object -ComObject ADODB.Connection
try {
    $db.Open("Provider=Search.CollatorDSO.1;Extended Properties='Application=Windows'")
    $tag = $env:FILEPACE_TAG_SEARCH
    $sql = 'SELECT System.Keywords FROM SYSTEMINDEX WHERE System.Keywords IS NOT NULL'
    if ($tag) {
        $sql = "SELECT System.ItemPathDisplay FROM SYSTEMINDEX WHERE System.Keywords = '" + $tag.Replace("'", "''") + "'"
    }
    $rs = $db.Execute($sql)
    $values = [Collections.Generic.HashSet[string]]::new()
    while (!$rs.EOF) {
        foreach ($value in $rs.Fields.Item(0).Value) {
            if ($value -is [string]) { [void]$values.Add($value) }
        }
        $rs.MoveNext()
    }
    ConvertTo-Json -InputObject @($values) -Compress
} finally { if ($db.State) { $db.Close() } }
