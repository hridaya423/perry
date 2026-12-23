// One JPEG, one page. Cross-reference offsets count the encoded bytes,
// including the binary image stream, rather than JavaScript characters.
export function skyPDF(canvas) {
  const { width, height } = canvas;
  const binary = atob(canvas.toDataURL('image/jpeg', 0.96).split(',')[1]);
  const jpeg = Uint8Array.from(binary, (ch) => ch.charCodeAt(0));
  const chunks = [],
    offsets = [];
  const encoder = new TextEncoder();
  let length = 0;
  const write = (data) => {
    const bytes = typeof data === 'string' ? encoder.encode(data) : data;
    chunks.push(bytes);
    length += bytes.byteLength;
  };
  function object(body, stream) {
    offsets.push(length);
    write(`${offsets.length} 0 obj\n<<${body}>>\n`);
    if (stream) {
      write('stream\n');
      write(stream);
      write('\nendstream\n');
    }
    write('endobj\n');
  }
  const w = 792,
    h = Math.round((792 * height) / width);
  write('%PDF-1.4\n%âãÏÓ\n');
  object('/Type /Catalog /Pages 2 0 R');
  object('/Type /Pages /Kids [3 0 R] /Count 1');
  object(
    `/Type /Page /Parent 2 0 R /MediaBox [0 0 ${w} ${h}] /Resources << /XObject << /Sky 4 0 R >> >> /Contents 5 0 R`,
  );
  object(
    `/Type /XObject /Subtype /Image /Width ${width} /Height ${height} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length ${jpeg.length}`,
    jpeg,
  );
  const content = `q ${w} 0 0 ${h} 0 0 cm /Sky Do Q`;
  object('/Length ' + content.length, content);
  const xref = length;
  write(`xref\n0 ${offsets.length + 1}\n0000000000 65535 f \n`);
  for (const offset of offsets) write(String(offset).padStart(10, '0') + ' 00000 n \n');
  write(`trailer\n<< /Size ${offsets.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`);
  return new Blob(chunks, { type: 'application/pdf' });
}
