const { contextBridge, ipcRenderer } = require('electron');

contextBridge.exposeInMainWorld('SOW_steamHost', {
  signIn: () => ipcRenderer.invoke('steam:sign-in'),
  approveOrder: (order) => ipcRenderer.invoke('steam:approve-order', order),
});
