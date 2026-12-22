# Thock

เสียงคีย์บอร์ดแบบ Monkeytype ทุกครั้งที่พิมพ์ ในทุกแอปบน macOS

มีไอคอนบน menu bar และ Dock พร้อมหน้า Settings สำหรับเปิด/ปิดเสียง ปรับระดับเสียง และเลือก sound pack

## ความต้องการ

- macOS 13 ขึ้นไป บน Apple Silicon (arm64)
- ยังไม่รองรับ Windows

## ติดตั้ง

1. ดาวน์โหลด `.pkg` หรือ `.zip` จาก [Releases](https://github.com/leotawee/ThocKey/releases)
   - `.pkg`: ดับเบิลคลิกเพื่อติดตั้ง
   - `.zip`: แตกไฟล์ แล้วลาก `Thock.app` ไปไว้ใน Applications
2. ไฟล์ยังไม่ได้เซ็นด้วย Apple Developer ID ถ้า macOS บล็อก ให้เปิด **System Settings › Privacy & Security** แล้วกด **Open Anyway**
3. เปิด Thock แล้วกดดาวน์โหลด sound pack เริ่มต้น (`nk creams`)
4. เปิดสิทธิ์ให้ `Thock` ใน **System Settings › Privacy & Security › Accessibility**

### หลังอัปเดตแล้วเสียงหาย

แอปเซ็นแบบ ad-hoc macOS จึงมองว่าแต่ละรุ่นเป็นโปรแกรมใหม่ ให้ลบ `Thock` ออกจากรายการ Accessibility ด้วยปุ่ม `−` แล้วเพิ่มใหม่

## Sound pack

เลือกดาวน์โหลดได้จาก Settings (**get more**) ไฟล์เก็บที่ `~/Library/Application Support/thock/packs/<ชื่อ pack>/`

ใส่ไฟล์ `.wav` เองได้ (PCM 16/32-bit หรือ float32, mono หรือ stereo)

- ตั้งชื่อ `space`, `return`, `tab`, `delete`, `escape`, `shift`, `command`, `option`, `control`, `capslock`, `fn`, `left`, `right`, `up` หรือ `down` เพื่อผูกกับปุ่มนั้น
- ไฟล์ชื่ออื่นจะถูกสุ่มเล่นกับปุ่มที่เหลือ ต้องมีอย่างน้อย 1 ไฟล์

## Privacy

Thock ดักปุ่มแบบ listen-only เพื่อเลือกเสียง ไม่แก้ไข ไม่บันทึก และไม่ส่งข้อมูลการพิมพ์ออกไปไหน การเชื่อมต่อเน็ตมีเฉพาะตอนดาวน์โหลด sound pack จาก GitHub

## Build จาก source

ต้องมี Xcode Command Line Tools

```sh
make            # build/Thock.app
make install    # ติดตั้งลง ~/Applications แล้วเปิด
make release    # .pkg และ .zip
make uninstall
make clean
```

ทดสอบเสียงโดยไม่ต้องใช้สิทธิ์ Accessibility (ต้องมี sound pack แล้ว):

```sh
build/Thock.app/Contents/MacOS/Thock -t
```

## เครดิตเสียง

Sound pack ดาวน์โหลดจาก repository ของ [Monkeytype](https://github.com/monkeytypegame/monkeytype) (GPL-3.0) โดย repo นี้ไม่ได้แจกไฟล์เสียงมาด้วย

เสียง `nk creams` มาจากการบันทึกของ Glarses ([Monkeytype v1.4.15](https://github.com/monkeytypegame/monkeytype/releases/tag/v1.4.15))

Thock ไม่ใช่โปรเจกต์ของ Monkeytype และไม่มีส่วนเกี่ยวข้องกัน ชื่อสวิตช์และยี่ห้อเป็นของเจ้าของแต่ละราย

## ติดต่อ / ขอให้ลบ

ถ้าคุณเป็นเจ้าของเสียง ชื่อ หรือเนื้อหาใดและต้องการให้ลบหรือแก้ ติดต่อ [contact@meo.in.th](mailto:contact@meo.in.th)

## License

โค้ดของ Thock ใช้ [MIT](LICENSE) ส่วนเสียงเป็นไปตาม license ของเจ้าของ
