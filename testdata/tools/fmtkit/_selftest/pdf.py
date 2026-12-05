"""fmtkit.pdf 自测：生成多页中文报告、扫描件、AES/RC4 加密 PDF 各一份并登记 manifest。

全部内容为虚构测试数据（保留域名、文档地址段、RFC1918 运维地址、虚构单位与人名）。
"""
from __future__ import annotations

import base64
import datetime as _dt
import random

from ..manifest import planted
from ..pdf import PdfBuilder

DT = _dt.datetime(2024, 5, 20, 9, 30, 0)

# 扫描件 JPEG（560x340 灰度 baseline，96 dpi），图片中的文字见 SCAN_LINES。
# 由 PIL + 文泉驿正黑在开发环境一次性生成后内嵌；fmtkit.images 可用时优先用它现场生成。
SCAN_LINES = [
    "澜川商业银行股份有限公司 运维交接单（扫描件）",
    "服务器管理员账号：ops_admin",
    "临时口令：Scan#2024tmp",
    "VPN 网关：203.0.113.10  联系人：李四",
    "TEST SAMPLE - FICTIONAL DATA 虚构测试数据，仅供测试",
]
_SCAN_JPEG_B64 = (
    "/9j/4AAQSkZJRgABAQEAYABgAAD/2wBDABcQERQRDhcUEhQaGBcbIjklIh8fIkYyNSk5UkhXVVFIUE5bZoNvW2F8Yk5Qcptz"
    "fIeLkpSSWG2grJ+OqoOPko3/wAALCAFUAjABAREA/8QAGgABAAMBAQEAAAAAAAAAAAAAAAIDBAEFBv/EAEsQAAEEAQEEAwsK"
    "BQMCBQUBAAEAAgMEERIFEyExFEFRFSIyU1RhcZGSk7EjNDVScnOBocHRM0JVsuEGJHRjohYlYoKDQ2Sj0vDx/9oACAEBAAA/"
    "APpkREREREREREREREREREREREREREREREREREREREREREREREVU9iGu0OnkDATgEqnunR8pZ6j+yd1KPlLfUf2XO6lLyhvq"
    "P7J3UpePHsn9k7q0/Hf9h/Zc7q0/GH2HfsndWp9d3u3fsndWp9Z/u3fsndWr2y+7cndWr/1fdFO6tbsm90U7qV/qz+6Kd1IP"
    "F2PclO6cHirPuSndOHxNn3JTulF4i17krvdFnk9r3Sd0W+S2vdJ3Q7Klr3f+U6e7yK17v/KdOf5Da9j/ACnTpPILXsj906dL"
    "/T7XshOmzf0+z6gnTZv6dZ/JOmz/ANOsesJ0yx/Tp/aCdMsf06b22p0yz/TpfbanS7P9Ok941Ol2v6e/3rU6Vb/p7vetTpNz"
    "yA++anSLvkI98E397yFvvgm+v+RM98E320PI4vfBN7tHyOH3yb3aPkkHvk3u0fJYPepvNpeTV/elN5tLyet7wpvNpeIre8Ka"
    "9peJq+25Ne0vFVfacmraX1KvrcmdpdlX1uT/AMy7av8A3JjaX1qvqcmnaXjKvsuTRtLx1X2HJo2l4+t7BTd7S8ore7KbvaXl"
    "Nf3ZTd7R8qr+6KbraPlcHuk3W0fK4fcpudoeWRe5Tc7Q8tj9yE3F/wAtZ7kJuL3lw9yE6Pd8v/8AwhOi3PLz7pqdFt/1B/um"
    "p0S1/UZPdtXHVLIaT3Rl4DP8Nqt2fI+WhBJI7U9zcknr4rQixXxmejnx4+BWvQ36rfUu6W/VHqTA7AmAupk9qZPaUye0pqPa"
    "U1HtKaj2lMntKZPaUye1MoiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIii/wDhu9BWbZf0XX+x+pWtFjv/AMel9+PgVsRQ3sY5"
    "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"
    "pTirhxeI26dRGMq5ERERERERERERERERERvhD0rFsn5m771/xW1Fi2t8zb96z4rafCPpRFB8Mbw0Pja4NOWgjOD2qWOOUIBB"
    "BAIPUVx7GyNLXta5p5hwyCugADAGAOoLqZPai4uomT2oiIiInNERERcRdREREREREREREREREREREREQcwsWyvmj/vn/ABW1"
    "Fi2t8yH3rPitrvCPpRERERERERERERERERERERERERERERERERERERERERERBzCxbK+ayffP+K2osW1vmP8A8jPitrvCPpRE"
    "RERERERERERERERERERERERERERERERERERERERERBzWLZfzaX79/wAVtRYtrfMD9tnxC2u8I+lERERERERERERERERERERE"
    "REREREREREREREREREREREHNYtl/wJvv3/FbUWLa30e77Tf7gtp8I+lEUS9rXNaXAF3AAnmuNlY6V0bXAvYAXDszyXJp4a7Q"
    "6eVkbScAvdjJXIbMFgOMErJA3nodnCMna+xLCAdUQaSerjn9lIyRtOHSMB7C4Bc38Pjo/bCmq5bEUL4mSPDXSu0sHaVaiIq4"
    "54ZXFscsbyOYa8EhWIiKLpGMc1rnAF5w0E8zzURNEYzIJGlgyC7PAY5qMFuvYJEE7JCOYaVye3WrODZ52Rk8g4qwyxiLel7R"
    "HjOvPDHpVcFytZcWwTskcOJAPFWSSMhjdJK4NY0ZLj1BRFiF1bpAkBh06tfVjtVjSHNDmnIIyD2rqIiIiIiIiIiIiIiIiIiI"
    "iIiIsWzP4M//ACH/ABW1Fi2t9Hv+03+4LaeZRF47rEhfWlkDpHMsTABo4kAOwF2OvahmjkfLK11p5M27DToOO9HFp4DkpbTD"
    "om0O+fO4WmEZ05PPh1BURSkXb75Xz1tU0YOnSSMtwMniMLTWrvG1bINqc6Wxk5Le+8LgeC7WrwS375lgikO9bxcwH+QLu06l"
    "ZuzLLm1oWkROIIjAI4LRLbhqVWSTv0gtAAAyXHHIBedNHJPOyxfrvbFKNEZacugyeDiO0/ktsNqWKVta6xwkPBkrRlsn7FbV"
    "VAZyH9IaxpDzo0HOW9RPnVO1IZbGz5YoPDcBwzjIzxH4rC2akZYWzVZaMrXDQ7TgZ7NQ6le2W5cfYkrzNiZE8xsYWA6yOeT+"
    "y7csyM3IksNq625c1rdby7sAweHnWR+0bHc60WSF0kErGteWaS4OI5gjh1rYH2a+04IZZ96ydrsjSBoIGeHm9KxXrEJ2mD3S"
    "cwRsecAt7x3AYHDr4q7ZtSK1syEPsPnYHNe5nDSHcy0/iVbOGT7WrNrNbrgcXSvaMaW48E+nsXdmNbK65NI0OkdO5hJGe9bw"
    "A/8A7tVVSrHLJaqvBMMFgPYwcuIzj0Z6lZPos7Vrtrgaq7i6WRo4NGPBz5+xRlswW7jo3zxNgrnvg54Gt/Z6B8VljDJ/9KBr"
    "ZiHRQuLmsf6eDvMp1IpjcFYW5xEarJPDyQSersXA+3JsyxO63IJKrntbpOA7T1u7crRYkmnu0GMmfEyaJ7nhh58AVbTdJDtC"
    "em+V8rAxsjHPOSASQRnrW9EREREREREREREREREREREWPZv8Ox/yH/otiLFtb6Ok9LfiFtPNEXlbl8E9VsmMutSOGD1EOIWO"
    "vHWd0Vzqhk0yS71wrlwI77GTjjxwtFeq+zs2r0dzI91ZdINbTwAe7q/TgtUFBwkuG06OZtnTkNaW8AMcur1pUeyTadsxODmh"
    "kbcg54jVwVcJtDaF7o7IS3W3JkcR/IOWAm0Onu2fYD462kxuzpc4nl1cFubGySCMSMDu9HMcuC8m9HFTc5vQGBjiBHMXu0g/"
    "+rjwXo0KTKMGhri9zuL3k8z+gWpUwGch/SGxtOs6NBzlvVnzpaiklhLYZTFICC1w7R29oWSxXu3YhBYbBHESC9zCSTg54A8k"
    "NW5A+dtR8W7meX5fnLHHnjtXX07EdqOxXeyR4hETt8Tx45zkdapfsuw+K210sbn2HxvB4jGkjP8AhbZ6zpb9WwHNDYdeoHmc"
    "jHBVWaT5nWnNcwGaERMz1c8k+sKy7DYkqiKlIyF3AFzh/L5sdaqqV7dYMjAqthBy4N1aj2nJ5lSdUsRTyS0pY2CU5eyRpI1d"
    "owoPoWGUnRVrIZNI/XLK5vhZ54xy6lKpWt1gyMOqthB4hjHZP49q0Oq13EkwRknmS0LPW2cyHZfQ3FpLmFj3tGNWc/uuUqM1"
    "ezvpp2SYhEIDWY4A5BPFdbQLaVuvvB/uHSODtPg6vjhUWasvTdnNie5pijeN61uQDgc/StdWo6GWSaaXezSYBdp0gAcgAtSI"
    "iIiIiIiIiIiIiIiIiIiIsezuVn/kP/RbEWPa30bL+HxC2Ii4i6ii1jGAhjGtycnSMZKkiLhAcCHAEHmCOa6iIiIiIiIiIiIi"
    "IiIiIiIiIiIiIiIiIiIiIiLHs/naH/3D/wBFsRY9rfRk3oHxC1jkF1ERERERERERERERERERERERERERERERERERERERERER"
    "Fj2f4dv/AJDv0WxFj2r9GT+gfELW3wR6F1ERERERERERERERERERERERERERERERERERERERERERFjofxbn/ACHfotiLJtX6"
    "LsfZ/ULS3wG+gKSIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiLHQ/jXf+QfgFsRZNqfRdj7H6haWeA30BSRFxEBB"
    "5HKAg8jlU2LUdd8bHtkc6TOlsbC4nHPkq+ns8nt+4KnBcjnmfE1krHsaHESMLeBXZLUcVqOvJlrpBljiO9J7M9qR2WSWpYGA"
    "kxAa3dQJ6vSr0RVmeES7syxiT6hcM+pSc5rGlz3BrRzJOAFyOWOZuqKRkje1jgQoOt12S7p08bZPql4z6lcqprMFcAzysjB5"
    "ajjKmx7ZGB7HBzTxBByCpKEU0c8Ykhe17Dw1NPBcfNFHIyN8jWvk8BpPFyTTxV2a5pGxt5ZcVGC1BZBMErZNPPHMfgrlWyeK"
    "SaSJkgdJHjW0fy5ULFuvWLRPKGl3IYJJ/AKyKWOaMSRPD2O5OB4KaxS7R3ZlHRZiInBriCzmcY/m84XJtoGDfiSEtewNMbc+"
    "HngB6crU4ybnMbWGTHgudwz6Vhkt3m246zWVzI/iQ1znaG9p4BW1n2JLLw+3BIIjh7I2cQfTlbVmqWjZkstLA0QymMEHwsda"
    "0oiyz3RAHukrT6Gc34bpx28XLJS202zJJHuZXPDjpaA0HT1cCRxW2S0Y6cth0EjN20nQ/AJx6CVlftGyx5aakeRCZv458H2e"
    "ak29Y/2zpK0bY7Dg0ESkkZGeWlegiIiIiIiIiIiLHR+cXvvz8AtiLJtT6Ls/Y/ULSz+Gz7I+Cki86kRVv3Kzjhmd+zzNPP8A"
    "NedI2J5o2LgYI7E8kjtfLBHDP4ALbR3A2xjZ2Ojbr5XQcs1Z4Y6s+hZthk1N24n5G1I5p/8AS8E49YW3YfCg77+T+5d2hHvr"
    "tWPW5mtkg1NOC3gOK8qKzMNnWNoiwDPDL3wz3rwBgD8ea9DZce5uFpeZD0Vji4nOSSSqrstR0Mr27QnMjAXxt1HAcOWOC5Wf"
    "QbA1zdoWQX9+7S92C48zwC9mN7Xxtew5aRkHtUHGfpTQ1rNxpOpxPfB3VjzKwglpAOCRwI6l5dupUp7KeyRgkkcCGuI797zy"
    "I8+VwsfLcoVLffhkBleDyc4cOParJ2NrbWquhaGCwHRyBvDOBkH0qq/HHVpS14tnufGW8ZSAQM/zH+bh6F6NMAU4Q2TegMGH"
    "/W86yUmtm2jfllaHPZIIm5GdLQOpdoAQ7Ru1oxiIFsjWjk0uHEBap67bIYx73CMOy5rTjX5j5lk2DgbLYAOAkeMf+4qmxWbB"
    "tXZ8mp0kkkr9T3nj4PLzBehYhaSJ9wJpYgdAJxzWGq50m2nvni6NLucNj56254uz1r0pWGSJzA9zNQxqacEehedQhjr7YuRR"
    "N0tEUfwVlAa7+0JHjL2yiMHsaBwCUhu9qX4WDEfeSY6gSOK9BeJeH+4uu3cpxJD37ZMNb4PMZ4+oqd/dM2nWD6Tjre8Di35Q"
    "44Hn6eeF6VdoZEcQGDie9yD+PAleE/Mcsr4zfhhLsyyublz+rA4cB6VvqTOqSiDoboqz3aWPHE6uvX6e1em57Y2Oe84a0ZJ7"
    "AF4+xnPinfvuAu5nZnt7PVgr2VVYhdMxrWTPhIcHamcyB1ehWrBNQlklEu9Ezg7LWzAljPQARx85WKKvLYtzV3xwTRCUvll0"
    "uaWOPU055rfdj3exrEetz9MRGpxyT6VmjPTZZZIO+YypuQ4cnOIPAKBna6LZsJbK2RkrQ4Ojc0DDT1kYXsoiIiIiIiIiIix0"
    "fnN77/8ARbEWXan0XZ+wtEf8Jn2R8FJF5m16k87oZKo7/Bik447x3NW2qrnWdn7pgMUDzq5cBpwFubhpGBgBebUoP7kuq2Bo"
    "eXuc0g50nVlpVmx689ahu7QAlMjnHBznJ5qrasJsWqcLZTFr1guA44wMhTOyojeZLhogawDdD+ZwGAT6Aqdmsjh2hLFFNvWQ"
    "wBpd2d8Tj8FbLM7aY6PWDhXJ+VmcMAj6re3PapHXs1zjHE6Sm46tLBl0R68DrC2xvEkbXtzhwyMjBUHGfpTA1rOj6TqJPfau"
    "rHmVjs6TpALscAeWV5UNfaLZzYnhryz8muMpwwdjRp4LVYrzS7ixGWR2os8DktIPNvbhRZVnmsie25jSxhbGyInvc83ZPWo7"
    "naIhMG+gc0jTvXA68ejln8VfHXkrx1Ya7m7mIaX6+ZGOGPPlVyVZ47T7FN8bTKBvGSA4JHWMdaRVJoYJ3MlYbcx1GRze9B7M"
    "dmFfN0nSzoxh1Dwt5nH4YWTZ9S7TYyJ0ld0QeXOwHauJzwXJ6m0J7EEpmqjcPLmDS7jkY4q11a44smFmNlhoLSA0mNw847fO"
    "uwVJRbFq3K2SVrdDAxulrQeatYyy2s5rpmOnydLyzvRx4cFjZSvsty2W2q+uVrWkbo44cutXyVJRYNitOIpHtAkDmamux146"
    "irKlXozXlzzJLK7VI8jGo/oFoXm3dnMdDO9okllkc04c4kcx1cuSm6m63JLJYG7GNELWnJYAc6vT+isDrwqkbuI2A7SHau9I"
    "+t/hZbNR8VJ0ETJbE9hwMk3VkEcT2DsWiWk9lg2aUgilcflGO8CT09h86rsRWb85gkYYabHd/wAe+m8w7GrTbqtswhgcY3sO"
    "qN7ebCOS7VdZMZFtjGvacBzDkPHbjqUrELp4w1sz4SHB2pnM46vQrVkloVDrkNSOR5ycY4uKzUNmwlkr7NKNhfIXNY4Alrex"
    "apqbBRngqxxxmRpAAGBnz4UIqc7ImM6dKNLQMBjMD/tUZaM75a7jbfII5Q8teGgY/BvNb0RERERERERERY6Pzq/99+i2Isu0"
    "/oyz9gq+L+DH9kfBTREREXCASCQCRyOOS6ota1udLQ3JycDGVJERERERERERERERERERERERERERERERERERERY6Xzu/98Pg"
    "tiLLtL6Ms/dlXxfwI/sN+CmiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIix0vnd/70fBbEWbaX0bZ+7Kuh/gRfYb"
    "8FNERERERERERERERERERERERERERERERERERERERERERFjpfPL/AN63+1bEWbaP0dY+7Ktg+bxfYb8FYiIiIiIiIiIiIiIi"
    "IiIiIiIiIiIiIiIiIiIiIiIiIiIix0/nt/7xv9q2Is20Po+x92fgra/zaH7tvwViIi4mVzWz67fWukgEAkAnkM80yMgZGTyG"
    "VxzmsGXuDR2k4Cj0iDx8XthcdYgaSHTxAjmC8DCmHNLdQc0txnVnh61xkscgJjkY8DmWuBwq+m1MZ6VB71v7oblVoBdagGRk"
    "ZkbxHrVrHte0OY4OaeRacgrgljdIYw9pe0ZLQeIHoVUl6pE8slswse3m1zwCFKO3XmY98U8b2s8ItcCG+lTjkZNG2SJ7Xsdx"
    "DmnIKmqLtg1K+93bn9+1uBz4nCR2RJIGCCw3PW+IgetdsT7jdZYXbyRsfDqycZXHWmNuNrHwiwvJJAAGcfmpTS7uB8jGGXSM"
    "6WHiVndeeZjHBAJAI2yanSaMh2ccMeZcO0WGpHNG0Fz92Swni0OOFfHZY+1LXwWyR4OD/MO0JbnNaJr9GrL2sxnHM4UXWnMp"
    "unfA8OaTmMYJ4HmPiqYdpsnuOgjZqAOdQPDTpBz+eMLRVsCxWZNgN1ZwM9WSENgC42DA76Nz857CBj81SzaDpG6o6ry3JAJk"
    "YM4OOs+ZX1bAswmQMLMOLSCQeI9CuRUW7HRo2lrNb3vaxrc4ySVWL4dJIxlay8xu0uLWDGfWrq87LMIlYHNaSRhwwRg4PwWK"
    "baZj2c+wTE1+p26a53hNBxnCtj2jC+9LD0iDdta0sIkHfE5yOfmCW7U9eOy9sbXMjjL2O6sjmCqu6D4ZsTyRSRiNznGJhBaW"
    "44cSe1T6VY03HRxiUwyANZyJbpBP48VadoVGhuuxGwuaHaXuAOD5lki2q2S29u/r7psukd9glukYI7eK9VERERERERERY6fz"
    "699tn9q2Is9/5hY+7d8FOt81h+7b8Fai8zdN2htKyywC6Gvpa2PPAkjJJ7VfBB0Bs53n+3A1MaTnR2j0LDssPrXW7zP++jMu"
    "D9YHOPZK0gf+fWPPUb/cV5dR2z27Hh3lJzpXN06xERlxPDvlfZqTvm2bFI//AHUcLyH55PGCFoNhljaGzbBAZlsuoH+QhvEf"
    "gvSc2GzGWuDJYyeI4OC82jTqnaG0Aa8RDZGaRpHDvVRRdWAsCWjJM7pMnftiDh4Xatu1K731YmwQ7yOOQOfC041tHUqa0tCS"
    "9Hu4pKlgAjQ5mgPGOXYVKetA3bVJohYGmOTI0jB4BdZDEdvStMbC0VW4GOA74rrWtp7YbHEA2KxG5zmDkHNxx/NZIDu7dfaJ"
    "PC1K6N32TwZ/b+a17cY3uc52kZ3jOOOPhBWbV0isIG4YbEgj4cOB5/llQ2U5sT7VMEYhk1Mx9V3ED8OK3u8B3oXhOpmbZUD2"
    "GPW5sZBfM7LncDjicZKsjqPmkaBC5oZKNbt9gDHEjAcc8FXtxkYt1xDBvJC8SSDUe+GcAfiT+S7Ca7bIke1joJAC4lp+TaeD"
    "G8eXHJK1wwd/eZE8w7udrmlvIYaDy7FmsvMu0GPIwXiu7HZlzlRDjorT/wBKr/eV6k5e66K80MEokjeW8COAI4E8e1efZiid"
    "FNnZ9eIV5WB7mnJ5gn+UcMFehdqxRU3srwRMDnDOItWPPpA4leTUqxlznUstllBETZIzjSMDWCRz6+HbhatnUq3ShEYIyazH"
    "NcSwZJLu9J8+Ar9EL9sR7uo3gx5c58enJ1Ny4cOJ8/nXnGSNsLBopF3SDq1cXkbw+F3vAfovdpO1wamiAMJ73cHvfP1BaEXm"
    "SsnO2qr5nN3WXtjY37B74+ddnnGz7Vh7wdE7NTPO8cMekjHqU+i2G7KjrRvDHluJHdYzxdjz8SsdiSN+wooQxzpjAzSGxOd1"
    "DrAV7LFcbTnl3cm7dGwNO4fzBOerzhNoMbHBdbFkCSB0jx1auQ9GePqWCVjjHZkDSWaZhqxw5M/Yr0q7HPlu6JXRkStOWgHP"
    "eDtBVfS7fcyvZZPHqeGBzXR54uOM8CO1X0S+O7cikfqeXNkyBjILcZx+C3IiIiIiIiIiLHU+f3vtM/tWxFRe+Yz/AHbvgpVf"
    "mkH3bfgrUWCSKetdksV4t8yZoEjA4AgjkRnhyVcsFyzBMJRp37ms3YcDu2Z74+cnzLlnZm73U1TeOmheHNa+UkEdY4nhwWgV"
    "5O60k+n5J0AYDnr1E8lTBQe7YLKU4DZN2Rzzg5yD8FJsFmS3RnmYA6KN7Ze+BwSB6+Srk2a/uxHO0NdVcHGRh6nFuDw688F6"
    "MUUcLdMUbY25zhowMrPVryRXbkrwNEzmlmD2NwVnqsv1N8xlaKRr5nyNcZscCezC0zMtSRRvic2KZhyYycsd5j+6pfBbtzwO"
    "ssiiZC8SDQ4uLiOQ8wVs1eR+0qthunRE14dk8eIGPgqpoLbNpus12Qva6ERkPeWkEEnsKi6lal388j4xYfGY4w3OmMHnx6yl"
    "jY1V1R0cEMccob3kmMEEcjlXXq0tuhudTBKSwknOMggn4KVim21bjfO1j4WNOGOGcuPX6lBmz2wX2T1mxxR6CyRgGM9YI/FX"
    "2nSNrPMLC+QjDQO0/ovIFfcNY2vDZLA+JzmGEji0jLh6QFZXjIuzTzwWy3el8TBEcAkAaj5+Cus1t09s2p0j5bUTiceC0EYH"
    "oHFXzbNpyb18kOoycXHJz+CysMk1e8+COTE8jWs1DBxpa0nj2cVOzWkuWyIWmuIRwlxxc7HegeYZXLQe6vCx9bTalcwOMbct"
    "w1wPE9Q61derTS2Yp4jwjY8OaHYL84wM9XJRjpTSGw6zI1rLBy6JgyPBAxk+jzKFbpzGWIrEe+axrWx4IbrHEE59GMqutVuU"
    "nGTdtn+T0RsD+MYz4OTzHn8yuZVtwONiORkk0hzMx3BruzSerH5qyZth1syRQ/w4nMaXOADiS0j8OCqpVbdJ8ojETmuDe+e8"
    "jUccTgA9ZWqjFJDXLZgA8yPcdJyOLif1XL7JpKjmV3uZKSA1zeY4j8loWW2yU2q0kUevdl5PHHNpA/NUOoTXiH7QkDNPGOOE"
    "8GH62esrTWbaa17LTo5MeDI3gXekLKyvalqVqjwYYWxt3rg7vnYHgjs85V9mvKLDLNV2JBhr2OPevb+hHaj2WWPsyxMY579L"
    "Yw53ANHWfxJ4KFWg6pK18Upc1zTvmu/ndz1DsOSp0o5tViWePdOmeCGag7ADQOY9Coj2SWQMrCciAaS4hvfucDw49Q4Bdv7N"
    "fJCDTldHMAW6nPPfA8wT+a9JERERERERERY6v0hd9LP7VsRUXPmU/wB274LtP5nB9234K5ERERERERERERERERERERERERER"
    "ERERERERERERERERFjrfSV3/ANnwWxFTb+Zz/du+C5S+Ywfdt+CvRERERERERERERERERERERERERERERERERERERERERERY"
    "6/0pc9EfwWxFVZ+aTfdu+ChR+YV/u2/BaEREREREREREREREREREREREREREREREREREREREREREWOD6VufZj+C2Iq7HzWb7"
    "t3wKrofR9f7tvwWhERERERERERERERERERERERERERERERERERERERERERFjh+lrf2I/gtiKuf5tL9274KrZ/wBHV/uwtKIi"
    "IiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiLHD9L2vu41sRVz/N5fsO+Cq2d9G1vuwtKIiIiYTB7Ewewpg9hTSewppP"
    "YU0nsKYPYUwewpg9iLmUyO0Jqb9Yetc1t+s31prZ9dvrCbxn12e0FzeR+MZ7QTex+Nj9oJvYvGx+2FzfQ+Oj9sJv4fHRe2Fz"
    "pEHj4vbCdJr+Pi9sLnSq/lEXthc6ZW8oi9sJ02r5TF7YXOnVPKYvbC50+n5TF7QTuhT8qi9pc7o0vKovaTujS8qi9ad0qXlU"
    "frTunR8qj/Nc7p0fKo/zTunR8qZ+f7J3Uo+Us9R/Zc7qUvKG+o/sndSl48eyf2TurS8d/wBp/Zc7q0/Gn2HfsndWp9d3sO/Z"
    "O6tT6z/du/ZO6tXtk925O6tX/q+6Kd1a3ZN7op3Ur/Vn90U7qV/qWPclO6cHirPuSndOHxNn3JTulF4i17krvdJnk9r3Sd0W"
    "+S2vdJ3Q7Klr3X+U6efI7Xu/8p09/kNr2P8AKdOk8gtewP3Tp0vkFr2Qo1N7JfsTvgkha9jQA8c8Lcii9utjmnk4EetY2bOf"
    "GxrGXrLWtGAARwUugyeX2vaH7J0F/l1r2/8ACdAd5ba95/hO5/bbte8/wnc5vlVr3qdzmeU2vernc2Px9r3xTuZD46z74p3M"
    "g8bZ98U7lweMse+Kdy6/15/elO5Vbtm96U7lVf8Are9KdyqvZL7xydyqn1ZPeO/dO5VT6jveO/dO5VPxZ9t37rvcqn4n/vd+"
    "6dy6XiB7R/dO5dLydvtH913uXR8mb6z+6dzKPkzPWf3TuZR8lj/NO5lHyWP813ubR8lj9SdzaXksXqTudS8li9ld7n0/JYvZ"
    "ToFPyaL2V3oNTyaL2AnQqvk0XsBd6HW8ni9gLvRK3k8XsBd6NX8RF7ATo8HiIvYC7uIfExewE3MPiY/YC7uYvFR+wE3Ufio/"
    "ZCbuPxbPZC7u2eLZ7ITQz6jfUE0N+q31Lulv1R6kwOwJgdi6mSmT2lMntKaj2lNR7Smo9pTJ7SmT2lMntTJRERERERERERER"
    "ERERERERERERERERERERERERERERERERERERERERF//Z"
)


def scan_jpeg() -> tuple:
    """返回 (JPEG 字节, OCR 文字行, 来源说明)。优先 fmtkit.images，失败时用内嵌常量。"""
    try:
        from .. import images  # type: ignore
        for fn_name in ("scan_jpeg", "scanned_page_jpeg", "text_jpeg", "jpeg_with_text"):
            fn = getattr(images, fn_name, None)
            if fn is None:
                continue
            res = fn(lines=SCAN_LINES)
            data = getattr(res, "data", res)
            meta = getattr(res, "meta", {}) or {}
            # Linux 回退后端画不出汉字（cjk_rendered=False），那样的"扫描件"里没有可 OCR 的中文，改用常量
            if isinstance(data, (bytes, bytearray)) and data[:3] == b"\xff\xd8\xff" and \
                    meta.get("cjk_rendered", True) is not False:
                lines = meta.get("ocr_lines") or SCAN_LINES
                return bytes(data), list(lines), "fmtkit.images.%s" % fn_name
    except Exception:  # noqa: BLE001  images 模块不存在或接口不符时回退
        pass
    return base64.b64decode(_SCAN_JPEG_B64), list(SCAN_LINES), "内嵌常量"


def _check(art, values):
    txt = art.text
    for v in values:
        assert v in txt, "planted 值不在可抽取文本里：%r" % v


def build_report(rng: random.Random):
    """①多页中文巡检报告：标题、段落、跨页表格、URI 链接、Launch(UNC) 链接、文档属性。"""
    b = PdfBuilder()
    b.info(title="核心网络设备季度巡检报告（虚构）", author="王五", subject="澜川商业银行股份有限公司 运维部",
           keywords="巡检, 网络设备, TEST SAMPLE - FICTIONAL DATA", creator="fmtkit 自测", created=DT,
           modified=DT + _dt.timedelta(days=3), Company="澜川商业银行股份有限公司")
    b.heading("核心网络设备季度巡检报告")
    b.paragraph("编制单位：澜川商业银行股份有限公司 运维部　　编制人：王五　　联系电话：13800001234",
                size=10, keep=["13800001234"])
    b.heading("一、巡检概述", level=2)
    b.paragraph("本次巡检覆盖数据中心核心区与办公区共 %d 台网络设备，管理网段为 10.20.0.0/16，"
                "带外管理网段为 172.16.8.0/24。巡检内容包括配置备份、口令策略、日志与 SNMP 配置。"
                "所有地址与账号均为虚构测试数据。" % 42, indent=22, keep=["10.20.0.0/16", "172.16.8.0/24"])
    b.paragraph("发现问题：核心交换机 core-sw01 的本地管理员口令仍为 Fake@2024!，且与防火墙 fw-edge02 "
                "相同，存在口令复用风险；SNMP 团体字 public_ro_2024 未限制来源地址。"
                "Mixed English: please rotate the shared admin password before 2024-06-30.",
                indent=22, keep=["Fake@2024!", "public_ro_2024", "core-sw01", "fw-edge02"])
    b.heading("二、设备清单", level=2)
    models = ["S6720-30C", "CE6881-48S6CQ", "USG6650E", "S5735-L48T4X", "AR6280"]
    owners = ["张三", "李四", "王五", "赵六", "孙七"]
    rows = [["序号", "设备名称", "管理地址", "型号", "责任人", "备注"]]
    for i in range(1, 43):
        zone = "core" if i <= 8 else ("dist" if i <= 20 else "acc")
        rows.append([str(i), "%s-sw%02d" % (zone, i), "10.20.%d.%d" % (i // 10, 10 + i),
                     rng.choice(models), rng.choice(owners),
                     "口令已轮换" if rng.random() < 0.7 else "待整改：弱口令"])
    rows[1][5] = "本地口令 Fake@2024!"
    b.table(rows, col_widths=[0.07, 0.18, 0.17, 0.2, 0.12, 0.26], size=9, align=["c"])
    b.heading("三、相关链接", level=2)
    b.paragraph("运维门户（URI 动作）：", size=10)
    b.link(text="https://ops.example.com/portal?asset=core-sw01", uri="https://ops.example.com/portal?asset=core-sw01")
    b.paragraph("补丁安装程序（Launch 动作，指向 UNC 共享）：", size=10)
    b.launch(text=r"\\fs01.corp.example\share\tools\patch_installer.exe",
             path=r"\\fs01.corp.example\share\tools\patch_installer.exe", params="/quiet /norestart")
    b.paragraph("巡检脚本（Launch 动作，file: 规范）：", size=10)
    b.launch(text="file://fs01.corp.example/share/scripts/collect.bat",
             path="file://fs01.corp.example/share/scripts/collect.bat")
    b.paragraph("如有疑问请联系 noc@corp.example 。", size=10)
    return b.build(compress=True)


def build_scan():
    """②扫描件：单页纯图片（DCTDecode），文字只在图片里。"""
    jpeg, lines, src = scan_jpeg()
    b = PdfBuilder(footer=False)
    b.info(title="运维交接单（扫描件）", author="扫描仪 SCN-01", subject="TEST SAMPLE - FICTIONAL DATA 虚构测试数据",
           keywords="扫描件, TEST SAMPLE - FICTIONAL DATA", creator="fmtkit 自测", created=DT)
    b.image_page(jpeg, ocr_text=lines)
    art = b.build(compress=True)
    art.meta["jpeg_source"] = src
    return art


def build_encrypted_aes():
    """③AES-128 加密：工资明细表（用户口令 + 所有者口令 + 只允许打印）。"""
    b = PdfBuilder()
    b.info(title="2024年5月工资明细（内部）", author="人力资源部 赵六", subject="薪酬", created=DT)
    b.heading("2024 年 5 月工资明细（虚构）")
    b.paragraph("本表仅限人力资源部内部使用。打开口令另行通知。", size=10)
    rows = [["工号", "姓名", "手机号", "工资卡号", "实发金额"],
            ["E1001", "张三", "13900005678", "6222000000001221", "12,345.00"],
            ["E1002", "李四", "13900008765", "6222000000005678", "9,876.50"],
            ["E1003", "王五", "13900002468", "6222000000009012", "15,200.00"]]
    b.table(rows, col_widths=[60, 60, 110, 150, 90], align=["c", "c", "l", "l", "r"])
    return b.build(user_password="Pay#2024", owner_password="Owner#2024!", encryption="aes128",
                   permissions=["print"])


def build_encrypted_rc4():
    """④RC4-128 加密：VPN 账号分发表（只有用户口令）。"""
    b = PdfBuilder()
    b.info(title="VPN 账号分发表", author="网络安全组", created=DT)
    b.heading("VPN 账号分发表（虚构）")
    b.paragraph("VPN 网关 vpn.corp.example（203.0.113.10），预共享密钥 PSK-Example-7788。", keep=["PSK-Example-7788"])
    b.table([["账号", "初始口令", "到期日"], ["vpn_zhangsan", "Vpn#Init01", "2024-12-31"],
             ["vpn_lisi", "Vpn#Init02", "2024-12-31"]], col_widths=[150, 150, 120])
    return b.build(user_password="vpn2024", encryption="rc4")


def run(mb, rng: random.Random) -> None:
    """生成全部样本并登记到 ManifestBuilder。"""
    art = build_report(rng)
    _check(art, ["Fake@2024!", "10.20.0.0/16", "13800001234", "public_ro_2024", "王五",
                 "https://ops.example.com/portal?asset=core-sw01",
                 r"\\fs01.corp.example\share\tools\patch_installer.exe"])
    mb.add("pdf/network_inspection_report.pdf", art, format="pdf", title="核心网络设备季度巡检报告",
           features=["MULTI_PAGE", "TABLE", "LINK_ACTION", "HYPERLINK", "DOC_PROPERTIES", "pdf_launch_action",
                     "UNC_PATH", "HEADER_FOOTER"],
           risks=["PASSWORD", "SNMP_COMMUNITY", "INTERNAL_TOPOLOGY", "EXTERNAL_LINK",
                  "PHONE"],
           planted=[planted("PASSWORD", "Fake@2024!", location="第1页正文与设备清单表格", entity="PASSWORD"),
                    planted("SNMP_COMMUNITY", "public_ro_2024", location="第1页正文", entity="PASSWORD"),
                    planted("INTERNAL_TOPOLOGY", "10.20.0.0/16", location="第1页正文", entity="CIDR"),
                    planted("PHONE", "13800001234", location="第1页编制信息", entity="PHONE"),
                    planted("PERSONAL_INFO", "王五", location="文档属性 Author", entity="PERSON"),
                    planted("EXTERNAL_LINK", "https://ops.example.com/portal?asset=core-sw01",
                            location="链接注释 /URI", entity="URL"),
                    planted("EXTERNAL_LINK", r"\\fs01.corp.example\share\tools\patch_installer.exe",
                            location="链接注释 /Launch /Win /F", entity="FILE_PATH")],
           notes="页数 %d；Launch 动作含 UNC 与 file: 两种形式" % art.meta["pages"])

    art = build_scan()
    mb.add("pdf/scanned_handover.pdf", art, format="pdf", title="运维交接单（扫描件）",
           features=["SCANNED_PAGE", "OCR", "DOC_PROPERTIES"],
           risks=["PASSWORD", "VPN_CONFIG"],
           planted=[planted("PASSWORD", "Scan#2024tmp", location="扫描图片第1页", entity="PASSWORD", verify=False),
                    planted("VPN_CONFIG", "203.0.113.10", location="扫描图片第1页", entity="IP", verify=False)],
           ocr_text=art.meta["ocr_lines"],
           notes="纯图片页（DCTDecode），无文字层；测试标记在 Info 与文件头注释中。JPEG 来源：%s"
                 % art.meta["jpeg_source"])

    art = build_encrypted_aes()
    _check(art, ["6222000000001221", "13900005678"])
    mb.add("pdf/payroll_2024_05_aes.pdf", art, format="pdf", title="2024年5月工资明细（AES-128 加密）",
           features=["ENCRYPTED", "TABLE", "DOC_PROPERTIES", "HEADER_FOOTER"],
           risks=["BANK_CARD", "PHONE", "PERSONAL_INFO", "CONFIDENTIAL_DOC"],
           planted=[planted("BANK_CARD", "6222000000001221", location="表格第2行", entity="BANK_CARD"),
                    planted("PHONE", "13900005678", location="表格第2行", entity="PHONE"),
                    planted("person", "张三", "表格第2行"), planted("person", "李四", "表格第3行"),
                    planted("phone", "13900008765", "表格第3行")],
           password="Pay#2024",
           notes="AES-128（V4 R4 /AESV2）；所有者口令 Owner#2024!；权限只允许打印")

    art = build_encrypted_rc4()
    _check(art, ["PSK-Example-7788", "Vpn#Init01"])
    mb.add("pdf/vpn_accounts_rc4.pdf", art, format="pdf", title="VPN 账号分发表（RC4-128 加密）",
           features=["ENCRYPTED", "TABLE", "HEADER_FOOTER"],
           risks=["VPN_CONFIG", "PASSWORD"],
           planted=[planted("VPN_CONFIG", "PSK-Example-7788", location="正文", entity="KEY"),
                    planted("PASSWORD", "Vpn#Init01", location="表格第2行", entity="PASSWORD")],
           password="vpn2024", notes="RC4-128（V2 R3）；所有者口令与用户口令相同")
