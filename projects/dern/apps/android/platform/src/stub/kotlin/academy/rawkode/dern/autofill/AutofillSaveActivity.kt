package academy.rawkode.dern.autofill

import android.app.Activity
import android.os.Bundle
import androidx.fragment.app.FragmentActivity

/** Stub AutofillSaveActivity used when dern-mobile native Rust library is not bundled. */
class AutofillSaveActivity : FragmentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setResult(Activity.RESULT_CANCELED)
        finish()
    }
}
