"""仅使用模拟网络与时钟，不触发发布或连接生产商店。"""
import io
import json
import unittest
import urllib.error
from unittest.mock import Mock, patch

import sync_tool_store as publication


class PublicationTests(unittest.TestCase):
    def setUp(self):
        self.key = "a" * 64
        self.store = publication.Store("https://store.example/store/", self.key, "nasdiag")
        self.sleep = patch.object(publication.time, "sleep")
        self.sleep.start()
        self.addCleanup(self.sleep.stop)

    def result(self, state, current="1.2.3"):
        return {"release_id": 12, "tag": "v1.2.3", "status": state, "current_version": current}

    def test_https_and_credential_validation(self):
        for root in ("http://store.example", "https://user:pass@store.example", "https://store.example?key=value", "https://store.example/#fragment", ""):
            with self.subTest(root=root), self.assertRaises(RuntimeError):
                publication.Store(root, self.key, "nasdiag")
        with self.assertRaises(RuntimeError):
            publication.Store("https://store.example", "", "nasdiag")

    def test_official_semver_is_compared_numerically(self):
        self.assertGreater(publication.version("v1.10.0"), publication.version("1.2.0"))
        for value in ("1.2.3-beta", "1.2.3+build", "01.2.3", None):
            with self.subTest(value=value), self.assertRaises(RuntimeError):
                publication.version(value)

    def test_pending_running_and_success(self):
        self.store.request = Mock(side_effect=[self.result("pending"), self.result("running"), self.result("succeeded")])
        self.assertEqual(publication.synchronize(self.store, 12, "v1.2.3")["status"], "succeeded")
        self.assertEqual(self.store.request.call_args_list[0].kwargs["payload"], {"release_id":12,"tag":"v1.2.3"})

    def test_restart_reposts_the_same_release(self):
        self.store.request = Mock(side_effect=[self.result("pending"), publication.MissingStatus(), self.result("succeeded")])
        publication.synchronize(self.store, 12, "v1.2.3")
        self.assertEqual(self.store.request.call_args_list[0], self.store.request.call_args_list[2])

    def test_superseded_must_really_have_a_newer_version(self):
        self.store.request = Mock(return_value=self.result("superseded", "1.2.4"))
        publication.synchronize(self.store, 12, "v1.2.3")
        for state, current in (("superseded","1.2.3"),("succeeded","1.2.2"),("failed","1.2.3"),("unknown","1.2.3")):
            self.store.request = Mock(return_value=self.result(state,current))
            with self.subTest(state=state, current=current), self.assertRaises(RuntimeError):
                publication.synchronize(self.store, 12, "v1.2.3")

    def test_other_release_results_are_rejected(self):
        for field, value in (("release_id",13),("tag","v1.2.4")):
            result = self.result("succeeded")
            result[field] = value
            self.store.request = Mock(return_value=result)
            with self.subTest(field=field), self.assertRaises(RuntimeError):
                publication.synchronize(self.store, 12, "v1.2.3")

    def test_timeout_does_not_publish_or_build(self):
        self.store.request = Mock(return_value=self.result("pending"))
        with patch.object(publication.time,"monotonic",side_effect=[0,1801]), self.assertRaisesRegex(RuntimeError,"30 分钟"):
            publication.synchronize(self.store,12,"v1.2.3")

    def test_request_retains_subpath_and_never_follows_redirects(self):
        reply = Mock()
        reply.__enter__ = Mock(return_value=reply)
        reply.__exit__ = Mock(return_value=False)
        reply.read.return_value = json.dumps(self.result("succeeded")).encode()
        self.store.opener.open = Mock(return_value=reply)
        self.store.request("GET",release_id=12)
        request = self.store.opener.open.call_args.args[0]
        self.assertEqual(request.full_url,"https://store.example/store/api/integrations/v1/nasdiag/releases/12")
        self.assertEqual(request.get_header("Authorization"),"Bearer " + self.key)
        with self.assertRaises(RuntimeError):
            publication.NoRedirect().redirect_request(request,None,302,"",{},"https://other.example")

    def test_deadline_stops_retrying_without_another_network_request(self):
        self.store.opener.open = Mock(side_effect=urllib.error.URLError("offline"))
        with patch.object(publication.time, "monotonic", side_effect=[0, 1, 2]), self.assertRaisesRegex(RuntimeError, "30 分钟"):
            self.store.request("GET", release_id=12, deadline=2)
        self.assertEqual(self.store.opener.open.call_count, 1)
        self.assertEqual(self.store.opener.open.call_args.kwargs["timeout"], 2)

    def test_failure_includes_the_store_reason(self):
        result = self.result("failed")
        result["message"] = "安装包签名验证失败"
        self.store.request = Mock(return_value=result)
        with self.assertRaisesRegex(RuntimeError, "安装包签名验证失败"):
            publication.synchronize(self.store, 12, "v1.2.3")

    def test_retryable_requests_have_a_finite_limit(self):
        for code in (429,503):
            self.store.opener.open = Mock(side_effect=urllib.error.HTTPError("https://store.example",code,"",{},io.BytesIO()))
            with self.subTest(code=code), self.assertRaisesRegex(RuntimeError,"有限重试"):
                self.store.request("POST",payload={"release_id":12,"tag":"v1.2.3"})
            self.assertEqual(self.store.opener.open.call_count,5)
        self.store.opener.open = Mock(side_effect=urllib.error.URLError("offline"))
        with self.assertRaises(RuntimeError):
            self.store.request("GET",release_id=12)
        self.assertEqual(self.store.opener.open.call_count,5)

    def test_rejected_requests_are_not_retried(self):
        for code in (400,401,403,404):
            self.store.opener.open = Mock(side_effect=urllib.error.HTTPError("https://store.example",code,"",{},io.BytesIO()))
            with self.subTest(code=code), self.assertRaises(RuntimeError):
                self.store.request("POST",payload={"release_id":12,"tag":"v1.2.3"})
            self.assertEqual(self.store.opener.open.call_count,1)


if __name__ == "__main__":
    unittest.main()
