function result(request) {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}

export async function openHistoryPagingHost() {
  const request = indexedDB.open(`history-paging-${crypto.randomUUID()}`, 1);
  request.onupgradeneeded = () => {
    const rows = request.result.createObjectStore("messages", { keyPath: ["userId", "id"] });
    rows.createIndex("account", "userId");
  };
  const db = await result(request);
  const unused = () => { throw new Error("unexpected storage write"); };

  return {
    db,
    loadSnapshot({ metadataOnly }) {
      if (!metadataOnly) throw new Error("opening a page must not preload messages");
      return "{}";
    },
    saveMessages({ userId, messages }) {
      const tx = db.transaction("messages", "readwrite");
      const store = tx.objectStore("messages");
      for (const message of messages) {
        store.put({ userId, id: message.serverId || message.clientMsgId, message });
      }
      return new Promise((resolve, reject) => {
        tx.oncomplete = () => resolve();
        tx.onabort = () => reject(tx.error);
      });
    },
    async readMessages(query) {
      const store = db.transaction("messages", "readonly").objectStore("messages");
      const records = await result(store.index("account").getAll(query.userId));
      const messages = records.map(record => record.message);
      if (query.kind === "ids") {
        return JSON.stringify(messages.filter(row =>
          query.ids.includes(row.serverId) || query.ids.includes(row.clientMsgId)));
      }
      if (query.kind !== "timeline" || query.afterSeq !== undefined || query.oldestSeq !== undefined) {
        throw new Error("unexpected paging query");
      }
      const rows = messages.filter(row => row.conversationId === query.conversationId);
      const confirmed = rows.filter(row => row.conversationSeq > 0 && row.conversationSeq < (query.beforeSeq ?? Infinity));
      confirmed.sort((left, right) => right.conversationSeq - left.conversationSeq);
      const local = query.beforeSeq === undefined ? rows.filter(row => !row.conversationSeq) : [];
      return JSON.stringify([...confirmed.slice(0, query.limit), ...local]);
    },
    saveMessage: unused, saveConversation: unused, saveCursor: unused, savePendingSend: unused,
    deleteMessage: unused, deleteConversation: unused, deletePendingSend: unused, commitOutgoing: unused,
  };
}

export async function closeHistoryPagingHost({ db }) {
  db.close();
  await result(indexedDB.deleteDatabase(db.name));
}
