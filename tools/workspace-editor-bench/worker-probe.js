self.onmessage = ({ data }) => self.postMessage(`pong:${data}`);
