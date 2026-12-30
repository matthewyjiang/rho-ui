use jni::{
    JNIEnv, JavaVM,
    errors::Result,
    objects::{JByteArray, JObject, JString, JValue},
};
use std::path::PathBuf;

fn attached<T>(run: impl FnOnce(&mut JNIEnv<'_>) -> Result<T>) -> std::result::Result<T, ()> {
    // SAFETY: NSH installs its process-lifetime VM before constructing the app.
    let vm =
        unsafe { JavaVM::from_raw(ndk_context::android_context().vm().cast()) }.map_err(|_| ())?;
    let mut env = vm.attach_current_thread().map_err(|_| ())?;
    let result = env.with_local_frame(32, run);
    if env.exception_check().map_err(|_| ())? {
        env.exception_clear().map_err(|_| ())?;
        return Err(());
    }
    result.map_err(|_| ())
}

pub(super) fn directory() -> std::result::Result<PathBuf, ()> {
    Ok(private_dir()?.join("pairing"))
}

pub(crate) fn private_dir() -> std::result::Result<PathBuf, ()> {
    attached(|env| {
        let raw = env.get_raw();
        // SAFETY: this attached thread has a live JNI table. NSH retains the global
        // application reference; only wrap our own local copy in this frame.
        let copy = unsafe { (**raw).NewLocalRef }.expect("JNI provides NewLocalRef");
        // SAFETY: NSH installed this application context for the lifetime of the VM.
        let local = unsafe { copy(raw, ndk_context::android_context().context().cast()) };
        // SAFETY: the new reference belongs to this local frame alone.
        let context = unsafe { JObject::from_raw(local) };
        let dir = env
            .call_method(context, "getNoBackupFilesDir", "()Ljava/io/File;", &[])?
            .l()?;
        let path = env
            .call_method(dir, "getAbsolutePath", "()Ljava/lang/String;", &[])?
            .l()?;
        let path: String = env.get_string(&JString::from(path))?.into();
        Ok(PathBuf::from(path))
    })
}

fn store<'a>(env: &mut JNIEnv<'a>) -> Result<JObject<'a>> {
    let provider = env.new_string("AndroidKeyStore")?;
    let store = env
        .call_static_method(
            "java/security/KeyStore",
            "getInstance",
            "(Ljava/lang/String;)Ljava/security/KeyStore;",
            &[(&provider).into()],
        )?
        .l()?;
    env.call_method(
        &store,
        "load",
        "(Ljava/security/KeyStore$LoadStoreParameter;)V",
        &[(&JObject::null()).into()],
    )?;
    Ok(store)
}

pub(super) fn generate(alias: &str) -> std::result::Result<(), ()> {
    attached(|env| {
        let store = store(env)?;
        let name = env.new_string(alias)?;
        if env
            .call_method(
                store,
                "containsAlias",
                "(Ljava/lang/String;)Z",
                &[(&name).into()],
            )?
            .z()?
        {
            return Ok(false);
        }
        let builder = env.new_object(
            "android/security/keystore/KeyGenParameterSpec$Builder",
            "(Ljava/lang/String;I)V",
            &[(&name).into(), JValue::Int(1 | 2)],
        )?; // PURPOSE_ENCRYPT | PURPOSE_DECRYPT
        for (method, value) in [
            ("setBlockModes", "GCM"),
            ("setEncryptionPaddings", "NoPadding"),
        ] {
            let value = env.new_string(value)?;
            let values = env.new_object_array(1, "java/lang/String", value)?;
            env.call_method(
                &builder,
                method,
                "([Ljava/lang/String;)Landroid/security/keystore/KeyGenParameterSpec$Builder;",
                &[(&values).into()],
            )?;
        }
        let spec = env
            .call_method(
                builder,
                "build",
                "()Landroid/security/keystore/KeyGenParameterSpec;",
                &[],
            )?
            .l()?;
        let algorithm = env.new_string("AES")?;
        let provider = env.new_string("AndroidKeyStore")?;
        let generator = env
            .call_static_method(
                "javax/crypto/KeyGenerator",
                "getInstance",
                "(Ljava/lang/String;Ljava/lang/String;)Ljavax/crypto/KeyGenerator;",
                &[(&algorithm).into(), (&provider).into()],
            )?
            .l()?;
        env.call_method(
            &generator,
            "init",
            "(Ljava/security/spec/AlgorithmParameterSpec;)V",
            &[(&spec).into()],
        )?;
        env.call_method(generator, "generateKey", "()Ljavax/crypto/SecretKey;", &[])?;
        Ok(true)
    })?
    .then_some(())
    .ok_or(())
}

fn cipher<'a>(env: &mut JNIEnv<'a>, alias: &str, iv: Option<&[u8]>) -> Result<JObject<'a>> {
    let store = store(env)?;
    let name = env.new_string(alias)?;
    let key = env
        .call_method(
            store,
            "getKey",
            "(Ljava/lang/String;[C)Ljava/security/Key;",
            &[(&name).into(), (&JObject::null()).into()],
        )?
        .l()?;
    let mode = env.new_string("AES/GCM/NoPadding")?;
    let cipher = env
        .call_static_method(
            "javax/crypto/Cipher",
            "getInstance",
            "(Ljava/lang/String;)Ljavax/crypto/Cipher;",
            &[(&mode).into()],
        )?
        .l()?;
    if let Some(iv) = iv {
        let bytes = env.byte_array_from_slice(iv)?;
        let params = env.new_object(
            "javax/crypto/spec/GCMParameterSpec",
            "(I[B)V",
            &[JValue::Int(128), (&bytes).into()],
        )?;
        env.call_method(
            &cipher,
            "init",
            "(ILjava/security/Key;Ljava/security/spec/AlgorithmParameterSpec;)V",
            &[JValue::Int(2), (&key).into(), (&params).into()],
        )?;
    } else {
        env.call_method(
            &cipher,
            "init",
            "(ILjava/security/Key;)V",
            &[JValue::Int(1), (&key).into()],
        )?;
    }
    Ok(cipher)
}

fn finish(env: &mut JNIEnv<'_>, cipher: &JObject<'_>, aad: &[u8], input: &[u8]) -> Result<Vec<u8>> {
    let data = env.byte_array_from_slice(aad)?;
    env.call_method(cipher, "updateAAD", "([B)V", &[(&data).into()])?;
    let bytes = env.byte_array_from_slice(input)?;
    let result = env
        .call_method(cipher, "doFinal", "([B)[B", &[(&bytes).into()])?
        .l()?;
    env.convert_byte_array(JByteArray::from(result))
}

pub(super) fn seal(alias: &str, aad: &[u8], input: &[u8]) -> std::result::Result<Vec<u8>, ()> {
    attached(|env| {
        let cipher = cipher(env, alias, None)?;
        let iv = env.call_method(&cipher, "getIV", "()[B", &[])?.l()?;
        let mut bytes = env.convert_byte_array(JByteArray::from(iv))?;
        bytes.extend(finish(env, &cipher, aad, input)?);
        Ok(bytes)
    })
}

pub(super) fn open(alias: &str, aad: &[u8], sealed: &[u8]) -> std::result::Result<Vec<u8>, ()> {
    let (iv, ciphertext) = sealed.split_at_checked(12).ok_or(())?;
    attached(|env| {
        let cipher = cipher(env, alias, Some(iv))?;
        finish(env, &cipher, aad, ciphertext)
    })
}
