// Compile as a Windows application. No disk or network access.
using System;
using System.Windows.Forms;
using System.Drawing;

class Sandbox : Form {
    [STAThread]
    static void Main() {
        Application.EnableVisualStyles();
        var form = new Sandbox {
            Text = "LocalPC QA Sandbox", ClientSize = new Size(540, 430),
            StartPosition = FormStartPosition.CenterScreen,
            Font = new Font("Segoe UI", 11)
        };
        var editor = new TextBox { Name = "qaEditor", AccessibleName = "QA Text", Location = new Point(24,22), Width = 480 };
        var button = new Button { Name="qaApply", Text="Apply QA", Location = new Point(24,68), Size=new Size(220,40) };
        var status = new Label { Text="Waiting", Location = new Point(24,126), Size = new Size(490,36) };
        var list = new ListBox { Location = new Point(24,180), Size=new Size(490,225) };
        for(int i=1;i<=100;i++) list.Items.Add("Item " + i);
        button.Click += delegate { button.Text = "Applied QA"; status.Text = "Result " + editor.Text; };
        form.Controls.AddRange(new Control[]{editor, button, status, list});
        form.KeyPreview = true;
        form.KeyDown += (sender, e) => { if (e.KeyCode == Keys.F7) status.Text = "Keyboard QA"; };
        Application.Run(form);
    }
}
