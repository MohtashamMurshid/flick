// Copy buttons: <button data-copy="id"> copies the text of the element #id.

export function setUpCopyButtons(): void {
  for (const button of document.querySelectorAll<HTMLButtonElement>("[data-copy]")) {
    const source = document.getElementById(button.dataset.copy ?? "");
    const label = button.querySelector(".copy-label");
    if (!source || !label) continue;

    let timer = 0;
    button.addEventListener("click", async () => {
      const text = (source.textContent ?? "").trim();
      let copied = false;
      try {
        await navigator.clipboard.writeText(text);
        copied = true;
      } catch {
        // No clipboard access (older browsers, or permission refused): select
        // the text so the visitor can copy it themselves.
        const range = document.createRange();
        range.selectNodeContents(source);
        const selection = window.getSelection();
        selection?.removeAllRanges();
        selection?.addRange(range);
      }
      label.textContent = copied ? "Copied" : "Selected; copy it with your keyboard";
      button.classList.toggle("is-copied", copied);
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        label.textContent = "Copy";
        button.classList.remove("is-copied");
      }, 2000);
    });
  }
}
