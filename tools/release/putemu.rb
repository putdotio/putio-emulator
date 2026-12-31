class Putemu < Formula
  desc "Offline put.io API emulator for building and testing clients"
  homepage "https://github.com/putdotio/homebrew-tap"
  url "<url macos-arm64>"
  version "<version>"
  sha256 "<sha256 macos-arm64>"
  license "MIT"

  on_macos do
    depends_on arch: :arm64
    depends_on macos: :tahoe
  end

  on_linux do
    on_arm do
      url "<url linux-arm64>"
      sha256 "<sha256 linux-arm64>"
    end
    on_intel do
      url "<url linux-x64>"
      sha256 "<sha256 linux-x64>"
    end
  end

  def install
    bin.install "putilator"
    bin.install_symlink bin/"putilator" => "putemu"
    prefix.install "LIBRARY-LICENSES.txt"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/putilator --version")
    assert_match version.to_s, shell_output("#{bin}/putemu --version")

    port = free_port
    pid = spawn bin/"putilator", "start", "--port", port.to_s
    begin
      list = "http://127.0.0.1:#{port}/v2/files/list?oauth_token=putilator-token"
      assert_match "Films", shell_output("curl -s --retry 9 --retry-connrefused '#{list}'")
    ensure
      Process.kill "TERM", pid
      Process.wait pid
    end
  end
end
