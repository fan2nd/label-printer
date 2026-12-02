.PHONY: mac-app
mac-app:
	cargo build --release --locked
	mkdir -p target/release/label-printer.app/Contents/MacOS
	mkdir -p target/release/label-printer.app/Contents/Resources
	$(RM) target/release/label-printer.app/Contents/Resources/Noto-OFL.txt
	cp assets/fonts/OFL.txt target/release/label-printer.app/Contents/Resources/Cubic-11-OFL.txt
	cp assets/fonts/FreeType-LICENSE.txt target/release/label-printer.app/Contents/Resources/
	cp assets/Info.plist target/release/label-printer.app/Contents/Info.plist
	install -m 755 target/release/label-printer target/release/label-printer.app/Contents/MacOS/label-printer
	codesign --force --sign - target/release/label-printer.app
