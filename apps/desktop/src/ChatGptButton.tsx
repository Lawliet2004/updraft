/** The approved format from https://developers.openai.com/siwc/website. The
 * label, the logo files and the two colour pairs must stay as they are. */
export function ChatGptButton({ onClick, disabled }: { onClick: () => void; disabled?: boolean }) {
  return (
    <button
      type="button"
      className="chatgpt"
      data-oai-siwc-button=""
      onClick={onClick}
      disabled={disabled}
    >
      <img src="/chatgpt-logo-white.svg" alt="" className="on-black" />
      <img src="/chatgpt-logo-black.svg" alt="" className="on-white" />
      <span>Continue with ChatGPT</span>
    </button>
  );
}
