# Разбирает присланный текст и отдаёт дерево. Сам текст не выполняется никогда.
# Просьба: строка base64 от UTF-16. Ответ: строка узлов «вид:детей:base64», сначала узел, потом его дети.
$ErrorActionPreference = 'Stop'
$utf8 = [Text.UTF8Encoding]::new($false)
$from = [IO.StreamReader]::new([Console]::OpenStandardInput(), $utf8)
$to = [IO.StreamWriter]::new([Console]::OpenStandardOutput(), $utf8)
$to.AutoFlush = $true
$out = [Text.StringBuilder]::new()
$hidden = [Reflection.BindingFlags]'Instance,NonPublic,Public'
$format = [Management.Automation.Language.ExpandableStringExpressionAst].GetProperty('FormatExpression', $hidden)

function Put($kind, $text, $kids) {
    $kids = @(foreach ($kid in $kids) { if ($null -ne $kid) { $kid } })
    [void]$out.Append($kind).Append(':').Append($kids.Count).Append(':')
    [void]$out.Append([Convert]::ToBase64String($utf8.GetBytes([string]$text))).Append(' ')
    foreach ($kid in $kids) { Walk $kid }
}

function Pairs($pairs) {
    foreach ($pair in $pairs) { $pair.Item1; $pair.Item2 }
}

function Member($kind, $node, $arguments) {
    if ($node.Static) { $kind = 'Static' + $kind }
    if ($node.Member -is [Management.Automation.Language.StringConstantExpressionAst]) {
        Put $kind $node.Member.Value (@($node.Expression) + $arguments)
    } else {
        Put 'Unknown' 'имя вычисляется' (@($node.Expression, $node.Member) + $arguments)
    }
}

function Walk($node) {
    $name = $node.GetType().Name
    switch ($name) {
        'StringConstantExpressionAst' { Put 'Str' $node.Value; break }
        'CommandAst' { Put 'Cmd' $node.InvocationOperator (@($node.CommandElements) + $node.Redirections); break }
        'CommandParameterAst' { Put 'Param' $node.ParameterName @($node.Argument); break }
        'VariableExpressionAst' {
            Put $(if ($node.Splatted) { 'Splat' } else { 'Var' }) $node.VariablePath.UserPath
            break
        }
        'PipelineAst' { Put 'Pipe' '' $node.PipelineElements; break }
        'CommandExpressionAst' { Put 'Expr' '' (@($node.Expression) + $node.Redirections); break }
        'ConstantExpressionAst' { Put 'Num' $node.Value; break }
        'ExpandableStringExpressionAst' { Put 'Text' $format.GetValue($node) $node.NestedExpressions; break }
        'MemberExpressionAst' { Member 'Member' $node @(); break }
        'InvokeMemberExpressionAst' { Member 'Call' $node $node.Arguments; break }
        'TypeExpressionAst' { Put 'Type' $node.TypeName.FullName; break }
        'ConvertExpressionAst' { Put 'Cast' $node.Type.TypeName.FullName @($node.Child); break }
        'BinaryExpressionAst' { Put 'Bin' $node.Operator @($node.Left, $node.Right); break }
        'UnaryExpressionAst' { Put 'Un' $node.TokenKind @($node.Child); break }
        'ParenExpressionAst' { Put 'Paren' '' @($node.Pipeline); break }
        'SubExpressionAst' { Put 'Sub' '' @($node.SubExpression); break }
        'ArrayExpressionAst' { Put 'Array' '' @($node.SubExpression); break }
        'ArrayLiteralAst' { Put 'List' '' $node.Elements; break }
        'HashtableAst' { Put 'Hash' '' @(Pairs $node.KeyValuePairs); break }
        'IndexExpressionAst' { Put 'Index' '' @($node.Target, $node.Index); break }
        'ScriptBlockExpressionAst' { Put 'Code' '' @($node.ScriptBlock); break }
        'UsingExpressionAst' { Put 'Group' '' @($node.SubExpression); break }
        'AssignmentStatementAst' { Put 'Set' $node.Operator @($node.Left, $node.Right); break }
        'StatementBlockAst' { Put 'Group' '' (@($node.Statements) + $node.Traps); break }
        'NamedBlockAst' { Put 'Group' '' (@($node.Statements) + $node.Traps); break }
        'ScriptBlockAst' {
            if ($node.UsingStatements.Count -or $node.ScriptRequirements -or $node.DynamicParamBlock) {
                Put 'Unknown' 'подключает чужой код'
            } else {
                Put 'Group' '' @($node.ParamBlock, $node.BeginBlock, $node.ProcessBlock, $node.EndBlock)
            }
            break
        }
        'ParamBlockAst' { Put 'Group' '' (@($node.Parameters) + $node.Attributes); break }
        'ParameterAst' { Put 'Given' $node.Name.VariablePath.UserPath (@($node.DefaultValue) + $node.Attributes); break }
        'AttributeAst' { Put 'Group' '' (@($node.PositionalArguments) + @($node.NamedArguments | ForEach-Object Argument)); break }
        'TypeConstraintAst' { Put 'Type' $node.TypeName.FullName; break }
        'IfStatementAst' { Put 'If' '' (@(Pairs $node.Clauses) + $node.ElseClause); break }
        'ForEachStatementAst' { Put 'Each' $node.Variable.VariablePath.UserPath @($node.Condition, $node.Body); break }
        'ForStatementAst' { Put 'Loop' '' @($node.Initializer, $node.Condition, $node.Iterator, $node.Body); break }
        'WhileStatementAst' { Put 'Loop' '' @($node.Condition, $node.Body); break }
        'DoWhileStatementAst' { Put 'Loop' '' @($node.Body, $node.Condition); break }
        'DoUntilStatementAst' { Put 'Loop' '' @($node.Body, $node.Condition); break }
        'SwitchStatementAst' { Put 'Switch' '' (@($node.Condition) + @(Pairs $node.Clauses) + $node.Default); break }
        'TryStatementAst' { Put 'Try' ([int]($null -ne $node.Finally)) (@($node.Body) + $node.CatchClauses + $node.Finally); break }
        'CatchClauseAst' { Put 'Group' '' @($node.Body); break }
        'TrapStatementAst' { Put 'Group' '' @($node.Body); break }
        'ReturnStatementAst' { Put 'Flow' '' @($node.Pipeline); break }
        'ExitStatementAst' { Put 'Flow' '' @($node.Pipeline); break }
        'ThrowStatementAst' { Put 'Flow' '' @($node.Pipeline); break }
        'BreakStatementAst' { Put 'Flow' ''; break }
        'ContinueStatementAst' { Put 'Flow' ''; break }
        'FunctionDefinitionAst' {
            if ($node.IsWorkflow) { Put 'Unknown' 'workflow' }
            else { Put 'Func' $node.Name (@($node.Parameters) + $node.Body) }
            break
        }
        'FileRedirectionAst' { Put $(if ($node.Append) { 'Append' } else { 'Write' }) $node.FromStream @($node.Location); break }
        'MergingRedirectionAst' { Put 'Merge' ''; break }
        default { Put 'Unknown' $name }
    }
}

$to.WriteLine('готов')
while ($null -ne ($line = $from.ReadLine())) {
    [void]$out.Clear()
    try {
        $text = [Text.Encoding]::Unicode.GetString([Convert]::FromBase64String($line))
        $errors = $null
        $tree = [Management.Automation.Language.Parser]::ParseInput($text, [ref]$null, [ref]$errors)
        if ($errors.Count) {
            Put 'Error' $errors[0].Message
        } else {
            Walk $tree
        }
    } catch {
        [void]$out.Clear()
        Put 'Unknown' $_.Exception.Message
    }
    $to.WriteLine($out.ToString())
}
