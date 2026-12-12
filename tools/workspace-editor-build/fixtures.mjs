// Data fixtures for both a fake Dioxus channel and WebView UI tests.
export const epoch = '18446744073709551615';
export const hostile = {
  path: 'src/файл </script> "\'.tsx',
  text: 'const x = "<img src=x onerror=alert(1)>";\n// </script> ${window.injected = true}\u2028😀',
};
export const cases = {
  lf: { before: 'a😀b\nпосле', after: 'a😃b\nпосле!', path: 'main.rs' },
  crlf: {
    path: 'main.py', before: 'abc\r\n😀b\r\nc', after: 'abc\n😃b\nZ\nc',
    disk: 'abc\r\n😃b\r\nZ\r\nc', edit: { from: 5, to: 8, insert: '😃b\r\nZ' },
  },
  mixed: { path: 'mixed.txt', before: 'crlf\r\nlf\ncr\r' },
};

export const open = (path, text, { version = epoch, readonly = false } = {}) => ({
  kind: 'open', path, text, epoch: version, readonly,
});
