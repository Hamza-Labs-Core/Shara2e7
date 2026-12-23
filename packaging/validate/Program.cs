// SPDX-License-Identifier: MPL-2.0
// Checks every .pptx in a folder against the Open XML schema and the package
// rules, as Microsoft's own SDK reads them. Fails when one of them is bad.
using DocumentFormat.OpenXml;
using DocumentFormat.OpenXml.Packaging;
using DocumentFormat.OpenXml.Validation;

var files = Directory.GetFiles(args[0], "*.pptx");
if (files.Length == 0)
{
    Console.Error.WriteLine("no presentations to check");
    return 1;
}
var failed = false;
foreach (var file in files.Order())
{
    try
    {
        using var document = PresentationDocument.Open(file, false);
        var errors = new OpenXmlValidator(FileFormatVersions.Office2019).Validate(document).ToList();
        Console.WriteLine($"{Path.GetFileName(file)}: {errors.Count} errors");
        foreach (var error in errors.Take(40))
        {
            Console.WriteLine($"  {error.Part?.Uri} {error.Path?.XPath}: {error.Description}");
        }
        failed |= errors.Count > 0;
    }
    catch (Exception e) when (e is InvalidOperationException or OpenXmlPackageException or InvalidDataException)
    {
        Console.WriteLine($"{Path.GetFileName(file)}: cannot be read: {e.Message}");
        failed = true;
    }
}
return failed ? 1 : 0;
